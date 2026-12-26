import SwiftUI

/// Makes or edits a task: its name, how it starts, its steps and its brain.
/// Saving sends the version that was opened, so a change made somewhere else
/// is never written over without asking.
struct AutomationEditSheet: View {
    @ObservedObject var store: AutomationItemsStore

    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var hub = AgentHubStore.shared
    @ObservedObject private var models = ModelStore.shared
    @ObservedObject private var computers = RuntimeRelayStore.shared
    @State private var draft: FlowDefinition
    @State private var opened: FlowDefinition
    @State private var path: [String] = []
    @State private var problems: [FlowProblem] = []
    @State private var message: String?
    @State private var newer: FlowDefinition?
    @State private var saving = false
    /// The computer this phone is connected to.
    @State private var here: String?
    @State private var address: AutomationFlowClient.Address?
    @State private var makingAddress = false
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
                AutomationStartFields(draft: $draft, problem: problems.first { $0.stepId == nil && $0.field.hasPrefix("start") }?.message,
                                      isHere: draft.runsOn == nil || draft.runsOn == here, isMoving: isMoving, isSaved: !isNew && draft == opened,
                                      address: address, making: makingAddress) { Task { await makeAddress() } }
                runsOn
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
                    Button(!isNew && draft == opened ? "Close" : "Cancel") { if draft == opened { dismiss() } else { confirmLeave = true } }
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
        .task {
            await computers.refresh()
            here = await AutomationFlowClient.computerInUse()
        }
        .task {
            guard draft.start?.source == "webhook", !draft.needsAddress else { return }
            do { address = try await AutomationFlowClient.shared.address(of: draft) } catch is CancellationError {} catch {
                address = .init(task: draft, problem: AutomationItemsStore.message(error))
            }
        }
    }

    // MARK: Where it runs

    /// A saved task that gets another computer.
    private var isMoving: Bool { !isNew && opened.runsOn != nil && draft.runsOn != opened.runsOn }

    @ViewBuilder
    private var runsOn: some View {
        let now = draft.runsOn ?? here ?? ""
        let device = computers.devices.first { $0.id == now }
        if !computers.devices.isEmpty || !now.isEmpty {
            Section("Runs on") {
                Picker("Computer", selection: Binding(get: { now }, set: { draft.fields["runsOn"] = $0.isEmpty ? .null : .string($0) })) {
                    if now.isEmpty || (here == nil && opened.runsOn == nil) { Text("The connected computer").tag("") }
                    if !now.isEmpty, device == nil { Text("A computer that isn't here").tag(now) }
                    ForEach(computers.devices) { Text(Self.isUp($0) ? $0.displayName : "\($0.displayName) (off)").tag($0.id) }
                }
                if let device, !Self.isUp(device) { hint("That computer is off. The task can't run until it is on.") }
                if isMoving { hint("It moves there about a minute after you save.") }
                problem(nil, "runsOn")
            }
            .listRowBackground(Color("FillNeutral"))
        }
    }

    /// A cloud computer that sleeps wakes up by itself.
    private static func isUp(_ device: RelayRuntimeDevice) -> Bool { device.isOnline || device.isWakeable }

    private func hint(_ words: String) -> some View {
        Text(words).font(.footnote).foregroundColor(Color("TextSecondary"))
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
                ForEach(Array(problems.filter { $0.stepId == nil && $0.field != "name" && $0.field != "runsOn" && !$0.field.hasPrefix("start") }.enumerated()), id: \.offset) {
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
                        // The same kinds as on the web: a text or call has its "You say yes" step before it.
                        if ["bot", "code", "app", "command"].contains(step.kind) {
                            Button("Add a step beside it", systemImage: "square.split.2x1") {
                                message = nil
                                path.append(draft.addBeside(step.id))
                            }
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
        let notes = notes(step)
        return HStack(spacing: 12) {
            Image(systemName: known?.icon ?? "questionmark.circle").frame(width: 24).foregroundColor(Color("TextSecondary"))
            VStack(alignment: .leading, spacing: 1) {
                Text(step.title).foregroundColor(Color("TextPrimary"))
                ForEach(notes, id: \.self) { Text($0).font(.footnote).foregroundColor(Color("TextSecondary")) }
                if let found { Text(found.message).font(.footnote).foregroundColor(Theme.statusError) }
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    /// Where a step sits when it isn't simply after the one above it.
    private func notes(_ step: FlowStep) -> [String] {
        var out: [String] = []
        if let branch = step.branch, let check = draft.step(branch.of) { out.append("If \(check.title): \(branch.is)") }
        let before = step.after.compactMap { draft.step($0)?.title }
        if before.count > 1 { out.append("After \(before.formatted(.list(type: .and)))") }
        if draft.hasCompany(step.id) { out.append("At the same time") }
        return out
    }

    @ViewBuilder
    private func kinds(after id: String?, branch: String? = nil) -> some View {
        ForEach(FlowStep.names, id: \.kind) { kind in
            // A "Wait for all" comes with the two steps it waits for.
            if kind.kind == "all" {
                Button("Side by side", systemImage: "square.split.2x1") {
                    message = nil
                    path.append(draft.insertSideBySide(after: id, branch: branch))
                }
            } else {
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
        var ready = definition
        // The address belongs to the computer it was made on. The next one makes its own.
        if isMoving, ready.start?.source == "webhook", var start = ready.fields["start"]?.fields {
            start["triggerId"] = nil
            ready.fields["start"] = .object(start)
        }
        let placed = isNew || isMoving
        Task {
            defer { saving = false }
            do {
                let saved = try await store.save(ready)
                Haptics.light()
                if placed, let on = saved.runsOn, let here = await AutomationFlowClient.computerInUse(), on != here {
                    let name = computers.devices.first { $0.id == on }?.displayName ?? "The other computer"
                    store.notice = "Saved. \(name) picks it up in about a minute, and it shows here after that."
                }
                guard saved.needsAddress else { return dismiss() }
                draft = saved
                opened = saved
                address = nil
                path = []
                await makeAddress()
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

    /// Making the webhook writes its id into the task, as a new version.
    private func makeAddress() async {
        guard !makingAddress else { return }
        makingAddress = true
        defer { makingAddress = false }
        let secret = address?.secret
        var made = await AutomationFlowClient.shared.makeAddress(for: opened)
        made.secret = made.secret ?? secret
        address = made
        guard made.task.version != opened.version else { return }
        if draft == opened {
            draft = made.task
        } else {
            draft.fields["version"] = made.task.fields["version"]
            if draft.start?.source == "webhook", var start = draft.fields["start"]?.fields {
                start["triggerId"] = made.task.start?.triggerId.map(JSONValue.string)
                draft.fields["start"] = .object(start)
            }
        }
        opened = made.task
        await store.load()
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
    /// It runs on the connected computer, so what that one listens to counts.
    let isHere: Bool
    let isMoving: Bool
    let isSaved: Bool
    let address: AutomationFlowClient.Address?
    let making: Bool
    let makeAddress: () -> Void

    @Environment(\.openURL) private var openURL
    /// What was filled in for each way to start, kept while another is tried.
    @State private var tried: [String: [String: JSONValue]] = [:]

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

    private func change(to key: String, _ fresh: [String: JSONValue]) {
        tried[kind == "event" ? source : kind] = start
        set(tried[key] ?? fresh)
    }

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
            change(to: next, ["kind": .string("time"), "schedule": .object([
                "type": .string("cron"), "expression": .string("0 9 * * 1-5"), "timezone": .string(TimeZone.current.identifier),
            ])])
        case "event": pickSource("allternit")
        default: change(to: "ask", ["kind": .string("ask")])
        }
    }

    private func pickSource(_ next: String) {
        var fresh: [String: JSONValue] = ["kind": .string("event"), "source": .string(next)]
        switch next {
        case "allternit": fresh["event"] = .string("bot.needs_you")
        case "iphone": fresh["event"] = .string("alarm_stopped")
        case "github": fresh.merge(["event": .string("issues.opened"), "repo": .string("")]) { $1 }
        case "app": fresh.merge(["connectorId": .string(""), "event": .string("")]) { $1 }
        default: break
        }
        change(to: next, fresh)
    }

    @ViewBuilder
    private var event: some View {
        Picker("Where", selection: Binding(get: { source }, set: pickSource)) {
            Text("In Allternit").tag("allternit")
            Text("In another app").tag("app")
            Text("On my iPhone").tag("iphone")
            Text("On GitHub").tag("github")
            Text("A webhook").tag("webhook")
            if !["allternit", "app", "iphone", "github", "webhook"].contains(source) { Text("Something newer").tag(source) }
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
        case "app":
            AutomationAppStartFields(connectorId: start["connectorId"]?.text ?? "", event: start["event"]?.text ?? "", isHere: isHere) { app, event in
                set(["kind": .string("event"), "source": .string("app"), "connectorId": .string(app), "event": .string(event)])
            }
        case "webhook":
            webhook
        default:
            hint("\(AutomationWords.start(draft.start)). Change its details on your computer.")
        }
    }

    /// The task's own address. The computer it runs on makes it once the task is saved.
    @ViewBuilder
    private var webhook: some View {
        if making {
            HStack(spacing: 10) { ProgressView().controlSize(.small); Text("Getting the address") }
        } else if draft.needsAddress, !isSaved {
            hint("It gets an address of its own. Save to get the address. Anything that can send a POST there starts this task.")
        } else if isMoving {
            hint("Its address belongs to the computer it runs on now. Saving makes a new one on the other computer. The old one won't start this task any more.")
        } else if let url = address?.url, !url.isEmpty {
            copied("Send a POST to this address", url)
            if let secret = address?.secret { copied("Its secret, shown only now", secret) }
        } else if let problem = address?.problem {
            hint(draft.needsAddress ? "Saved, but its address isn't ready. \(problem)" : problem)
            Button("Try again", action: makeAddress)
        } else if address != nil || draft.needsAddress {
            hint("No public address yet.")
            Button("Make the address", action: makeAddress)
        } else {
            HStack(spacing: 10) { ProgressView().controlSize(.small); Text("Getting the address") }
        }
    }

    private func copied(_ title: String, _ value: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.caption).foregroundColor(Color("TextSecondary"))
                Text(value).font(.system(.footnote, design: .monospaced)).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            }
            Spacer(minLength: 0)
            Button {
                UIPasteboard.general.string = value
                Haptics.light()
            } label: {
                Image(systemName: "doc.on.doc").frame(width: 44, height: 44).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundColor(Color("TextSecondary"))
            .accessibilityLabel("Copy")
        }
    }

    private func hint(_ words: String) -> some View {
        Text(words).font(.footnote).foregroundColor(Color("TextSecondary"))
    }
}

/// What happens in a connected app, from the event list the account has.
private struct AutomationAppStartFields: View {
    let connectorId: String
    let event: String
    let isHere: Bool
    let put: (_ connectorId: String, _ event: String) -> Void

    @State private var events: [AutomationFlowClient.AppEvent] = []
    @State private var phase = "loading"
    @State private var started = false
    /// What the connected computer listens to, as "app event". Nil while unknown: then nothing is claimed.
    @State private var heard: Set<String>?

    private var apps: [String] {
        let all = Set(events.flatMap(\.servers) + (connectorId.isEmpty ? [] : [connectorId]))
        return all.filter { id in !["allternit", "github"].contains { id.lowercased().hasPrefix($0) } }.sorted { name($0) < name($1) }
    }

    private func name(_ id: String) -> String { McpEventsStore.label(id) }

    private func title(_ event: AutomationFlowClient.AppEvent) -> String {
        (event.title ?? "").isEmpty ? McpWatchStrip.eventTitle(event.name) : event.title ?? ""
    }

    var body: some View {
        Group {
            if phase == "loading", connectorId.isEmpty {
                HStack(spacing: 10) { ProgressView().controlSize(.small); Text("Loading your apps") }
            } else if phase == "failed", connectorId.isEmpty {
                hint("Couldn't load your apps.")
                Button("Try again") { Task { await load() } }
            } else if apps.isEmpty {
                hint("No connected app sends events yet.")
                NavigationLink("Connect an app") { ConnectionsSettingsView() }
            } else {
                let list = events.filter { $0.servers.contains(connectorId) }
                Picker("App", selection: Binding(get: { connectorId }, set: { put($0, "") })) {
                    if connectorId.isEmpty { Text("Pick an app").tag("") }
                    ForEach(apps, id: \.self) { Text(name($0)).tag($0) }
                }
                if !connectorId.isEmpty {
                    Picker("What", selection: Binding(get: { event }, set: { put(connectorId, $0) })) {
                        if event.isEmpty { Text("Pick what happens").tag("") } else if !list.contains(where: { $0.name == event }) {
                            Text(McpWatchStrip.eventTitle(event)).tag(event)
                        }
                        ForEach(list, id: \.name) { Text(title($0)).tag($0.name) }
                    }
                }
                if phase == "failed" {
                    hint("Couldn't load your apps.")
                    Button("Try again") { Task { await load() } }
                }
                if isHere, let heard, !event.isEmpty, !heard.contains("\(connectorId) \(event)") {
                    hint("This computer isn't listening for this yet, so it won't start the task. Turn the event on for \(name(connectorId)) first.")
                    NavigationLink("Open Connections") { ConnectionsSettingsView() }
                }
            }
        }
        // A Form puts this on every row, and rows come and go while it loads.
        .onAppear {
            guard !started else { return }
            started = true
            Task { await load() }
        }
    }

    private func load() async {
        phase = "loading"
        do {
            events = try await AutomationFlowClient.shared.appEvents()
            phase = "ready"
        } catch is CancellationError {
            return
        } catch {
            phase = "failed"
        }
        if let overview = try? await McpServersClient.shared.eventsOverview() {
            heard = Set(overview.subscriptions.filter { $0.status == "active" }.map { "\($0.connectorId) \($0.name)" })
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
