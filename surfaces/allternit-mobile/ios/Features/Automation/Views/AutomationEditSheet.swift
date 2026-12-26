import SwiftUI

/// Makes or edits a task: its name, how it starts, its steps and its brain.
/// Saving sends the version that was opened, so a change made somewhere else
/// is never written over without asking.
struct AutomationEditSheet: View {
    @ObservedObject var store: AutomationItemsStore

    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var hub = AgentHubStore.shared
    @ObservedObject private var models = ModelStore.shared
    @State private var draft: FlowDefinition
    @State private var opened: FlowDefinition
    @State private var path: [String] = []
    @State private var problems: [FlowProblem] = []
    @State private var message: String?
    @State private var newer: FlowDefinition?
    @State private var saving = false
    @State private var confirmLeave = false
    @State private var confirmDelete = false

    init(store: AutomationItemsStore, definition: FlowDefinition) {
        self.store = store
        _draft = State(initialValue: definition)
        _opened = State(initialValue: definition)
    }

    private var isNew: Bool { opened.id.isEmpty }

    var body: some View {
        NavigationStack(path: $path) {
            Form {
                notes
                Section {
                    TextField("Name", text: $draft.text("name"))
                    problem(nil, "name")
                }
                .listRowBackground(Color("FillNeutral"))
                AutomationStartFields(draft: $draft, problem: problems.first { $0.stepId == nil && $0.field.hasPrefix("start") }?.message)
                Section("Brain for its steps") {
                    AutomationBrainPicker(brain: $draft.optionalText("brain"), none: "Your computer's default")
                }
                .listRowBackground(Color("FillNeutral"))
                stepList
                if !isNew {
                    Section { Button("Delete this task", role: .destructive) { confirmDelete = true } }
                        .listRowBackground(Color("FillNeutral"))
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary"))
            .navigationTitle(isNew ? "New task" : "Edit task")
            .navigationBarTitleDisplayMode(.inline)
            .navigationDestination(for: String.self) { id in
                AutomationStepEditor(draft: $draft, stepId: id, problems: problems.filter { $0.stepId == id }) { path.removeAll { $0 == id } }
            }
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Cancel") { if draft == opened { dismiss() } else { confirmLeave = true } }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    if saving { ProgressView() } else {
                        Button("Save") { save(draft) }.fontWeight(.semibold).disabled(!isNew && draft == opened)
                    }
                }
            }
            .confirmationDialog("Leave without saving?", isPresented: $confirmLeave, titleVisibility: .visible) {
                Button("Leave", role: .destructive) { dismiss() }
                Button("Keep editing", role: .cancel) {}
            }
            .confirmationDialog("Delete \"\(opened.name)\"?", isPresented: $confirmDelete, titleVisibility: .visible) {
                Button("Delete", role: .destructive) { delete() }
                Button("Keep it", role: .cancel) {}
            } message: {
                Text("It stops starting by itself, and anything not sent yet is cancelled.")
            }
        }
        .interactiveDismissDisabled(draft != opened || saving)
        .presentationBackground(Color("BgPrimary"))
        .onAppear {
            hub.fetchAgentsIfNeeded()
            models.fetchModelsIfNeeded()
        }
    }

    @ViewBuilder
    private var notes: some View {
        if let newer {
            Section {
                Text("This was changed somewhere else since you opened it. Yours is not saved.")
                Button("Use the newer one") { adopt(newer) }
                Button("Save mine over it") {
                    var mine = draft
                    mine.fields["version"] = newer.fields["version"]
                    save(mine)
                }
            }
            .listRowBackground(Color("FillNeutral"))
        } else if let message {
            Section {
                Label(message, systemImage: "exclamationmark.circle")
                ForEach(Array(problems.filter { $0.stepId == nil && $0.field != "name" && !$0.field.hasPrefix("start") }.enumerated()), id: \.offset) {
                    Text($1.message)
                }
            }
            .listRowBackground(Color("FillNeutral"))
        }
    }

    @ViewBuilder
    private func problem(_ step: String?, _ field: String) -> some View {
        if let found = problems.first(where: { $0.stepId == step && $0.field == field }) {
            Text(found.message).font(.footnote).foregroundColor(Theme.statusError)
        }
    }

    // MARK: Steps

    private var stepList: some View {
        Section("Steps") {
            ForEach(draft.steps) { step in
                HStack(spacing: 10) {
                    Button { path.append(step.id) } label: { row(step) }.buttonStyle(.plain)
                    Menu {
                        if step.kind == "if" {
                            Menu("Add a step if yes") { kinds(after: step.id, branch: "yes") }
                            Menu("Add a step if no") { kinds(after: step.id, branch: "no") }
                        } else {
                            Menu("Add a step after this") { kinds(after: step.id) }
                        }
                        if draft.canRemove(step.id) {
                            Button("Remove", systemImage: "trash", role: .destructive) { remove(step.id) }
                        }
                    } label: {
                        Image(systemName: "ellipsis").frame(width: 44, height: 44).contentShape(Rectangle())
                    }
                    .foregroundColor(Color("TextSecondary"))
                    .accessibilityLabel("More for \(step.title)")
                }
            }
            Menu {
                kinds(after: draft.steps.last?.id, branch: draft.steps.last?.kind == "if" ? "yes" : nil)
            } label: {
                Label("Add a step", systemImage: "plus").frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            }
            .foregroundColor(Color("TextPrimary"))
        }
        .listRowBackground(Color("FillNeutral"))
    }

    private func row(_ step: FlowStep) -> some View {
        let known = FlowStep.names.first { $0.kind == step.kind }
        let found = problems.first { $0.stepId == step.id }
        let check = step.branch.flatMap { branch in draft.step(branch.of).map { "If \($0.title): \(branch.is)" } }
        return HStack(spacing: 12) {
            Image(systemName: known?.icon ?? "questionmark.circle").frame(width: 24).foregroundColor(Color("TextSecondary"))
            VStack(alignment: .leading, spacing: 1) {
                Text(step.title).foregroundColor(Color("TextPrimary"))
                if let check { Text(check).font(.footnote).foregroundColor(Color("TextSecondary")) }
                if let found { Text(found.message).font(.footnote).foregroundColor(Theme.statusError) }
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private func kinds(after id: String?, branch: String? = nil) -> some View {
        ForEach(FlowStep.names, id: \.kind) { kind in
            // "Wait for all" joins side by side steps, which are laid out on the computer's canvas.
            if kind.kind != "all" {
                Button(kind.name, systemImage: kind.icon) {
                    message = nil
                    path.append(draft.insert(kind.kind, after: id, branch: branch))
                }
            }
        }
    }

    private func remove(_ id: String) {
        let also = draft.remove(id)
        message = also.isEmpty ? nil : "Removed, with the steps only it led to: \(also.joined(separator: ", "))."
    }

    // MARK: Saving

    private func adopt(_ definition: FlowDefinition) {
        draft = definition
        opened = definition
        newer = nil
        message = nil
        problems = []
        path = []
    }

    private func save(_ definition: FlowDefinition) {
        problems = definition.problems()
        guard problems.isEmpty else {
            message = definition.steps.isEmpty ? "Add a step first." : "Some parts need fixing before this can be saved."
            return
        }
        saving = true
        message = nil
        Task {
            defer { saving = false }
            do {
                _ = try await store.save(definition)
                Haptics.light()
                dismiss()
            } catch FlowFailure.stale(let current) {
                newer = current
                path = []
            } catch FlowFailure.problems(let list, let words) {
                problems = list
                message = words
                path = []
            } catch {
                message = AutomationItemsStore.message(error)
                path = []
            }
        }
    }

    private func delete() {
        saving = true
        Task {
            defer { saving = false }
            do {
                try await store.delete(opened)
                dismiss()
            } catch FlowFailure.stale(let current) {
                newer = current
            } catch {
                message = AutomationItemsStore.message(error)
            }
        }
    }
}

// MARK: - Bindings into the definition

extension Binding where Value == FlowDefinition {
    func text(_ key: String) -> Binding<String> {
        Binding<String>(get: { wrappedValue.fields[key]?.text ?? "" }, set: { wrappedValue.fields[key] = .string($0) })
    }

    /// Nil is stored as null.
    func optionalText(_ key: String) -> Binding<String?> {
        Binding<String?>(get: { wrappedValue.fields[key]?.text }, set: { wrappedValue.fields[key] = $0.map(JSONValue.string) ?? .null })
    }
}

/// The models a task may use by itself. A saved one that isn't offered stays.
struct AutomationBrainPicker: View {
    @Binding var brain: String?
    let none: String
    @ObservedObject private var models = ModelStore.shared

    private func ref(_ model: RuntimeModel) -> String { model.id.contains("/") ? model.id : "\(model.provider)/\(model.id)" }

    var body: some View {
        let list = models.automationModels
        Picker("Brain", selection: $brain) {
            Text(none).tag(String?.none)
            if let brain, !list.contains(where: { ref($0) == brain }) { Text(AutomationWords.brain(brain)).tag(String?.some(brain)) }
            ForEach(list) { Text($0.name).tag(String?.some(ref($0))) }
        }
        if list.isEmpty, let problem = models.loadError {
            Button("Couldn't load the brains. Try again") { models.fetchModelsIfNeeded(force: true) }
                .font(.footnote)
                .accessibilityHint(problem)
        }
    }
}

// MARK: - How it starts

private struct AutomationStartFields: View {
    @Binding var draft: FlowDefinition
    let problem: String?

    @Environment(\.openURL) private var openURL

    /// iOS lets no app make an automation or fill in its action.
    private var setUpWords: String {
        let name = draft.name.trimmingCharacters(in: .whitespacesAndNewlines)
        let task = name.isEmpty ? "this task" : "\"\(name)\""
        return (draft.id.isEmpty ? "Save this task first. " : "")
            + "In Shortcuts, open Automation, tap +, and choose what should start it. Then add the action \"Run a Task or Workflow\" and pick \(task). "
            + "iOS doesn't let Allternit do this or pick the task for you. You do it once."
    }

    private static let allternit = [
        "call.ended", "bot.needs_you", "bot.message_received", "bot.run_completed", "task.failed", "computer.offline", "spend.alert", "reminder.due",
    ]
    private static let iphone = [
        "alarm_stopped", "arrived", "left", "focus_on", "message_received", "app_opened", "nfc_tag", "carplay_connected", "charging",
    ]
    private static let github = [
        ("issues.opened", "An issue is opened"), ("issues.labeled", "An issue gets a label"), ("pull_request.opened", "A pull request is opened"),
        ("pull_request.merged", "A pull request is merged"), ("push", "Something is pushed"),
    ]

    private var start: [String: JSONValue] { draft.fields["start"]?.fields ?? ["kind": .string("ask")] }
    private var kind: String { start["kind"]?.text ?? "ask" }
    private var source: String { start["source"]?.text ?? "" }

    private func set(_ fields: [String: JSONValue]) { draft.fields["start"] = .object(fields) }

    private func field(_ key: String) -> Binding<String> {
        Binding(get: { start[key]?.text ?? "" }, set: { value in
            var next = start
            next[key] = value.isEmpty && key != "repo" ? nil : .string(value)
            set(next)
        })
    }

    var body: some View {
        Section("How it starts") {
            Picker("Starts", selection: Binding(get: { kind }, set: pick)) {
                Text("When I ask").tag("ask")
                Text("At a time").tag("time")
                Text("When something happens").tag("event")
                if !["ask", "time", "event"].contains(kind) { Text("Something newer").tag(kind) }
            }
            if kind == "time" { AutomationTimeFields(schedule: start["schedule"]?.fields ?? [:]) { set(["kind": .string("time"), "schedule": .object($0)]) } }
            if kind == "event" { event }
            if let problem { Text(problem).font(.footnote).foregroundColor(Theme.statusError) }
        }
        .listRowBackground(Color("FillNeutral"))
    }

    private func pick(_ next: String) {
        switch next {
        case "time":
            set(["kind": .string("time"), "schedule": .object([
                "type": .string("cron"), "expression": .string("0 9 * * 1-5"), "timezone": .string(TimeZone.current.identifier),
            ])])
        case "event": set(["kind": .string("event"), "source": .string("allternit"), "event": .string("bot.needs_you")])
        default: set(["kind": .string("ask")])
        }
    }

    @ViewBuilder
    private var event: some View {
        Picker("Where", selection: Binding(get: { source }, set: { next in
            switch next {
            case "iphone": set(["kind": .string("event"), "source": .string(next), "event": .string("alarm_stopped")])
            case "github": set(["kind": .string("event"), "source": .string(next), "event": .string("issues.opened"), "repo": .string("")])
            default: set(["kind": .string("event"), "source": .string("allternit"), "event": .string("bot.needs_you")])
            }
        })) {
            Text("In Allternit").tag("allternit")
            Text("On my iPhone").tag("iphone")
            Text("On GitHub").tag("github")
            if !["allternit", "iphone", "github"].contains(source) {
                Text(source == "app" ? "In an app" : (source == "webhook" ? "A webhook" : "Something newer")).tag(source)
            }
        }
        switch source {
        case "allternit", "iphone":
            let list = source == "iphone" ? Self.iphone : Self.allternit
            Picker("What", selection: field("event")) {
                if let now = start["event"]?.text, !list.contains(now) { Text(now).tag(now) }
                ForEach(list, id: \.self) { Text(AutomationWords.start(FlowStart(kind: "event", source: source, event: $0))).tag($0) }
            }
            if source == "iphone" {
                TextField("Which one, like Home or Work (optional)", text: field("detail"))
                Button("Set up in Shortcuts", systemImage: "arrow.up.forward.app") {
                    if let url = URL(string: "shortcuts://") { openURL(url) }
                }
                hint(setUpWords)
            }
        case "github":
            TextField("Repository, like owner/name", text: field("repo")).textInputAutocapitalization(.never).autocorrectionDisabled()
            Picker("What", selection: field("event")) {
                if let now = start["event"]?.text, !Self.github.contains(where: { $0.0 == now }) { Text(now).tag(now) }
                ForEach(Self.github, id: \.0) { Text($0.1).tag($0.0) }
            }
            if start["event"]?.text == "issues.labeled" { TextField("Which label", text: field("label")).textInputAutocapitalization(.never) }
        default:
            hint("\(AutomationWords.start(draft.start)). Change its details on your computer.")
        }
    }

    private func hint(_ words: String) -> some View {
        Text(words).font(.footnote).foregroundColor(Color("TextSecondary"))
    }
}

private struct AutomationTimeFields: View {
    let schedule: [String: JSONValue]
    let put: ([String: JSONValue]) -> Void

    private var expression: String { schedule["expression"]?.text ?? "" }
    private var isOnce: Bool { schedule["type"]?.text == "once" }
    private var rule: AutomationRoutineRule? { isOnce ? nil : AutomationScheduleLogic.taskRule(expression) }
    /// A saved zone stays: the times shown are in it.
    private var zone: String { schedule["timezone"]?.text ?? TimeZone.current.identifier }

    private func save(_ rule: AutomationRoutineRule) {
        put(["type": .string("cron"), "expression": .string(rule.cron), "timezone": .string(zone)])
    }

    private func save(once date: Date) {
        put(["type": .string("once"), "expression": .string(date.formatted(.iso8601)), "timezone": .string(zone)])
    }

    private var choice: String {
        if isOnce { return "once" }
        switch rule?.repeatKind {
        case .daily: return "daily"
        case .weekdays: return "weekdays"
        case .weekly: return "weekly"
        case .monthly: return "monthly"
        case .interval: return "interval"
        case nil: return "custom"
        }
    }

    var body: some View {
        Picker("Repeats", selection: Binding(get: { choice }, set: pick)) {
            Text("Once").tag("once")
            Text("Every day").tag("daily")
            Text("Weekdays").tag("weekdays")
            Text("Certain days").tag("weekly")
            Text("Every month").tag("monthly")
            Text("Every few hours").tag("interval")
            if choice == "custom" { Text("Its own schedule").tag("custom") }
        }
        if isOnce {
            DatePicker("When", selection: Binding(get: { libraryParseDate(expression) ?? Date() }, set: { save(once: $0) }))
        } else if let rule {
            if rule.repeatKind == .weekly { AutomationDays(days: rule.days) { change(rule, \.days, $0) } }
            if rule.repeatKind == .monthly {
                Picker("Day", selection: Binding(get: { rule.dom?.first ?? 1 }, set: { change(rule, \.dom, [$0]) })) {
                    ForEach(1...31, id: \.self) { Text("\($0)").tag($0) }
                }
            }
            if rule.repeatKind == .interval {
                let gaps = Array(Set(AutomationRoutineRule.intervalChoices + [rule.every ?? 60])).sorted()
                Picker("Every", selection: Binding(get: { rule.every ?? 60 }, set: { change(rule, \.every, $0) })) {
                    ForEach(gaps, id: \.self) { Text($0 % 60 == 0 ? ($0 == 60 ? "Hour" : "\($0 / 60) hours") : "\($0) minutes").tag($0) }
                }
                if schedule["type"]?.text == "cron" {
                    time("From", rule.at) { change(rule, \.at, $0) }
                    time("Until", rule.until ?? rule.at) { change(rule, \.until, max($0, rule.at)) }
                }
            } else {
                time("At", rule.at) { change(rule, \.at, $0) }
            }
            if zone != TimeZone.current.identifier {
                Text("Times are in \(zone.replacingOccurrences(of: "_", with: " ")).").font(.footnote).foregroundColor(Color("TextSecondary"))
            }
        } else {
            Text("Its schedule was set by hand (\(expression)). It stays as it is unless you pick another.")
                .font(.footnote).foregroundColor(Color("TextSecondary"))
        }
    }

    private func change<T>(_ rule: AutomationRoutineRule, _ key: WritableKeyPath<AutomationRoutineRule, T>, _ value: T) {
        var next = rule
        next[keyPath: key] = value
        save(next)
    }

    private func pick(_ next: String) {
        let at = rule?.at ?? 540
        let all = AutomationRoutineRule.allDays
        switch next {
        case "once": save(once: Calendar.current.date(byAdding: .hour, value: 1, to: Date()) ?? Date())
        case "daily": save(AutomationRoutineRule(repeatKind: .daily, at: at, days: all))
        case "weekdays": save(AutomationRoutineRule(repeatKind: .weekdays, at: at, days: AutomationRoutineRule.weekdays))
        case "weekly": save(AutomationRoutineRule(repeatKind: .weekly, at: at, days: [1]))
        case "monthly": save(AutomationRoutineRule(repeatKind: .monthly, at: at, days: all, dom: [1]))
        case "interval": save(AutomationRoutineRule(repeatKind: .interval, at: 480, until: 1200, every: 120, days: all))
        default: break
        }
    }

    private func time(_ title: String, _ minute: Int, _ put: @escaping (Int) -> Void) -> some View {
        let calendar = Calendar.current
        let day = calendar.startOfDay(for: Date())
        return DatePicker(title, selection: Binding(
            get: { calendar.date(bySettingHour: minute / 60, minute: minute % 60, second: 0, of: day) ?? day },
            set: { put(calendar.component(.hour, from: $0) * 60 + calendar.component(.minute, from: $0)) }
        ), displayedComponents: .hourAndMinute)
    }
}

private struct AutomationDays: View {
    let days: [Int]
    let put: ([Int]) -> Void

    var body: some View {
        HStack(spacing: 6) {
            ForEach(0..<7, id: \.self) { day in
                let on = days.contains(day)
                Button {
                    let next = on ? days.filter { $0 != day } : (days + [day]).sorted()
                    if !next.isEmpty { put(next) }
                } label: {
                    Text(AutomationRoutineRule.dayShort[day].prefix(1))
                        .font(.system(.footnote, weight: .semibold))
                        .foregroundColor(Color(on ? "BgPrimary" : "TextPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 40)
                        .background(Circle().fill(on ? Color("TextPrimary") : Color("BgPrimary")))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(AutomationRoutineRule.dayShort[day])
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
    }
}
