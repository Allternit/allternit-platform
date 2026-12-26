import SwiftUI

/// The iPhone actions a step can use (the same list as the web editor).
struct AutomationPhoneActions: Decodable {
    struct Action: Decodable, Identifiable {
        let id: String
        let title: String
        let params: [String]
        let kind: String
    }
    struct App: Decodable, Identifiable {
        let id: String
        let name: String
        let actions: [Action]
    }

    let allternit: [Action]
    let apps: [App]

    static let shared: AutomationPhoneActions = Bundle.main.url(forResource: "iphone-actions", withExtension: "json")
        .flatMap { try? Data(contentsOf: $0) }
        .flatMap { try? JSONDecoder().decode(AutomationPhoneActions.self, from: $0) } ?? AutomationPhoneActions(allternit: [], apps: [])

    func actions(_ app: String) -> [Action] { app == "allternit" ? allternit : apps.first { $0.id == app }?.actions ?? [] }
}

/// One step's settings. Fields this build doesn't draw stay in the step.
struct AutomationStepEditor: View {
    @Binding var draft: FlowDefinition
    let stepId: String
    let problems: [FlowProblem]
    let close: () -> Void

    @ObservedObject private var hub = AgentHubStore.shared
    @State private var connectors: [Connector] = []
    @State private var newValue = ""

    private var step: FlowStep { draft.step(stepId) ?? FlowStep(fields: [:]) }
    private var isKnown: Bool { FlowStep.names.contains { $0.kind == step.kind } }

    var body: some View {
        Form {
            if step.fields.isEmpty {
                EmptyView()
            } else if isKnown {
                Section {
                    TextField("Name of this step", text: text("title", limit: 80))
                    problem("title")
                }
                .listRowBackground(Color("FillNeutral"))
                Group { fields }
                    .listRowBackground(Color("FillNeutral"))
                more.listRowBackground(Color("FillNeutral"))
                leftovers
                if draft.canRemove(stepId) {
                    Section {
                        Button("Remove step", role: .destructive) {
                            close()
                            _ = draft.remove(stepId)
                        }
                    }
                    .listRowBackground(Color("FillNeutral"))
                } else {
                    hint("It comes with a text or call, and goes when that goes.").listRowBackground(Color.clear)
                }
            } else {
                hint("This step was made in a newer Allternit. Update to change it. It is kept as it is.")
            }
        }
        .scrollContentBackground(.hidden)
        .background(Color("BgPrimary"))
        .navigationTitle(step.title)
        .navigationBarTitleDisplayMode(.inline)
        .task { if step.kind == "app" { connectors = ((try? await ConnectorsClient().listConnectors()) ?? []).sorted { $0.name < $1.name } } }
    }

    // MARK: Values

    private func set(_ key: String, _ value: JSONValue?) { draft.edit(step: stepId) { $0[key] = value } }

    private func text(_ key: String, limit: Int = 8000, optional: Bool = false) -> Binding<String> {
        Binding(get: { step.fields[key]?.text ?? "" }, set: { set(key, optional && $0.isEmpty ? nil : .string(String($0.prefix(limit)))) })
    }

    private func number(_ key: String, _ fallback: Int) -> Binding<Int> {
        Binding(get: { step.fields[key]?.whole ?? fallback }, set: { set(key, .number(Double($0))) })
    }

    @ViewBuilder
    private func problem(_ fields: String...) -> some View {
        if let found = problems.first(where: { p in fields.contains { p.field == $0 || p.field.hasPrefix("\($0).") } }) {
            Text(found.message).font(.footnote).foregroundColor(Theme.statusError)
        }
    }

    private func hint(_ words: String) -> some View {
        Text(words).font(.footnote).foregroundColor(Color("TextSecondary"))
    }

    /// Text that can hold results of earlier steps, shown as `[Find invoices: result]`.
    @ViewBuilder
    private func words(_ placeholder: String, _ value: Binding<String>, lines: ClosedRange<Int> = 1...4) -> some View {
        let results = draft.results(for: stepId)
        HStack(alignment: .top) {
            TextField(placeholder, text: Binding(
                get: { draft.readable(value.wrappedValue, for: stepId) },
                set: { value.wrappedValue = draft.stored($0, for: stepId, before: value.wrappedValue) }
            ), axis: .vertical)
            .lineLimit(lines)
            if !results.isEmpty {
                Menu {
                    ForEach(results, id: \.ref) { result in
                        Button(result.words) { value.wrappedValue += (value.wrappedValue.isEmpty ? "" : " ") + "{{\(result.ref)}}" }
                    }
                } label: {
                    Image(systemName: "plus.circle").frame(width: 32, height: 32)
                }
                .accessibilityLabel("Add a result of an earlier step")
            }
        }
    }

    @ViewBuilder
    private func bot(_ title: String, _ key: String) -> some View {
        let now = step.fields[key]?.text ?? ""
        if hub.agents.isEmpty, !hub.isLoading {
            hint("You have no bots yet. Make one under Bots, then pick it here.")
        }
        Picker(title, selection: text(key)) {
            if now.isEmpty { Text("Pick a bot").tag("") } else if hub.agent(withId: now) == nil { Text("A bot that isn't here").tag(now) }
            ForEach(hub.agents) { Text($0.name).tag($0.id) }
        }
        problem(key)
    }

    /// "Just one", or one for each in a list an earlier step made.
    @ViewBuilder
    private func forEach(max: Int = 50) -> some View {
        let now = step.fields["forEach"]?.text ?? ""
        let lists = draft.results(for: stepId).filter { result in ["items", "replies", "unreplied", "output"].contains { result.ref.hasSuffix(".\($0)") } }
        if !lists.isEmpty || !now.isEmpty {
            Picker("How many", selection: text("forEach", optional: true)) {
                Text("Just one").tag("")
                if !now.isEmpty, !lists.contains(where: { "{{\($0.ref)}}" == now }) { Text(draft.readable(now, for: stepId)).tag(now) }
                ForEach(lists, id: \.ref) { Text("One for each in \($0.words)").tag("{{\($0.ref)}}") }
            }
            if !now.isEmpty { hint("At most \(max) at a time.") }
            problem("forEach")
        }
    }

    // MARK: Each kind

    @ViewBuilder
    private var fields: some View {
        switch step.kind {
        case "bot", "code": agent
        case "app": app
        case "command": command
        case "plan": plan
        case "if": check
        case "all":
            Section("Go on when") {
                Picker("Go on when", selection: text("pass")) { Text("All pass").tag("all"); Text("One passes").tag("any") }.pickerStyle(.segmented)
                let before = step.after.compactMap { draft.step($0)?.title }
                if !before.isEmpty { hint("It waits for \(before.formatted(.list(type: .and))).") }
            }
        case "wait": wait
        case "ask": ask
        case "text": AutomationTextFields(draft: $draft, stepId: stepId, words: { AnyView(words($0, $1, lines: $2)) },
                                          bot: AnyView(bot("Which bot", "botId")), forEach: AnyView(forEach()),
                                          problems: problems)
        case "draft": writing
        case "call": call
        case "iphone": iphone
        case "replay": replay
        default: EmptyView()
        }
    }

    @ViewBuilder
    private var agent: some View {
        Section("What to do") {
            bot("Who does it", "botId")
            words(step.kind == "code" ? "Say what to build or fix" : "Say what it should do", text("instructions"), lines: 3...12)
            problem("instructions")
            AutomationBrainPicker(brain: Binding(get: { step.fields["brain"]?.text }, set: { set("brain", $0.map(JSONValue.string)) }), none: "The task's brain")
            problem("brain")
        }
        canUse
    }

    /// The web or the person's apps: a turn never has both. It is stored only
    /// when picked, so the computer decides for a step nobody set.
    private var canUse: some View {
        let outside = draft.takesOutsideData(stepId)
        let now = draft.reads(stepId)
        return Section("This step can use") {
            ForEach([("web", "The web"), ("apps", "Your apps")], id: \.0) { value, name in
                let off = value == "web" && outside
                Button {
                    Haptics.light()
                    set("reads", .string(value))
                } label: {
                    HStack {
                        Text(name).foregroundColor(Color(off ? "TextTertiary" : "TextPrimary"))
                        Spacer()
                        if now == value { Image(systemName: "checkmark").foregroundColor(Color("TextPrimary")) }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(off)
                .accessibilityAddTraits(now == value ? .isSelected : [])
            }
            if outside { hint(FlowDefinition.webIsOff) } else { problem("reads") }
            hint((now == "apps" ? "It can look things up in your apps, not on the web." : "It can look things up on the web, not in your apps.")
                + (step.kind == "plan" ? "" : " To send or change something, add a text, call or app step after it."))
        }
    }

    @ViewBuilder
    private var app: some View {
        let now = step.fields["connectorId"]?.text ?? ""
        Section("App") {
            Picker("App", selection: Binding(get: { now }, set: { next in
                draft.edit(step: stepId) { $0["connectorId"] = .string(next); $0["tool"] = .string(""); $0["args"] = .object([:]) }
            })) {
                if now.isEmpty { Text("Pick an app").tag("") } else if !connectors.contains(where: { $0.id == now }) { Text(AutomationWords.appName(now)).tag(now) }
                ForEach(connectors.filter { $0.executable || $0.id == now }) { Text($0.name).tag($0.id) }
            }
            problem("connectorId")
            TextField("Name of the action, like list_events", text: text("tool")).textInputAutocapitalization(.never).autocorrectionDisabled()
            problem("tool")
            forEach()
            hint("It asks you first every time, unless it only reads.")
        }
        values("With", "args", hintWords: nil)
    }

    private var command: some View {
        Group {
            Section("Command") {
                TextField("npm test", text: text("command", limit: 4000), axis: .vertical)
                    .font(.system(.callout, design: .monospaced)).textInputAutocapitalization(.never).autocorrectionDisabled()
                problem("command")
                hint("It runs on your computer and can do what you can do there. It doesn't ask first.")
            }
            values("Values it can use", "env", hintWords: "Put results of earlier steps here, then use them in the command as $NAME.")
        }
    }

    @ViewBuilder
    private var plan: some View {
        Section("What it should get done") {
            words("Check every page of my site and list the problems", text("goal", limit: 2000), lines: 3...10)
            problem("goal")
            Stepper("Up to \(step.fields["maxHelpers"]?.whole ?? 6) helpers", value: number("maxHelpers", 6), in: 1...6)
            Stepper("At most \(step.fields["maxMinutes"]?.whole ?? 30) minutes", value: number("maxMinutes", 30), in: 5...120, step: 5)
            AutomationBrainPicker(brain: Binding(get: { step.fields["brain"]?.text }, set: { set("brain", $0.map(JSONValue.string)) }), none: "The task's brain")
            hint("Gizzi writes its own plan first, then splits the work between helpers.")
        }
        canUse
    }

    @ViewBuilder
    private var check: some View {
        let rule = step.fields["rule"]?.fields ?? [:]
        Section("Question") {
            words("Did it work?", text("question", limit: 500))
            problem("question")
            Picker("Who decides", selection: Binding(get: { step.fields["decide"]?.text ?? "me" }, set: { next in
                draft.edit(step: stepId) {
                    $0["decide"] = .string(next)
                    $0["rule"] = next == "rule" ? .object(["path": .string(""), "op": .string("eq"), "value": .string("")]) : nil
                }
            })) { Text("Me").tag("me"); Text("Gizzi").tag("gizzi"); Text("A rule").tag("rule") }
            if step.fields["decide"]?.text == "rule" {
                let path = rule["path"]?.text ?? ""
                let results = draft.results(for: stepId)
                Picker("Check", selection: Binding(get: { path }, set: { setRule("path", .string($0)) })) {
                    if path.isEmpty { Text("Pick a result").tag("") } else if !results.contains(where: { $0.ref == path }) { Text(path).tag(path) }
                    ForEach(results, id: \.ref) { Text($0.words).tag($0.ref) }
                }
                Picker("How", selection: Binding(get: { rule["op"]?.text ?? "eq" }, set: { op in
                    setRule("op", .string(op))
                    if op == "exists" || op == "empty" { setRule("value", nil) } else if rule["value"] == nil { setRule("value", .string("")) }
                })) {
                    ForEach([("eq", "is"), ("ne", "is not"), ("contains", "contains"), ("gt", "is more than"), ("gte", "is at least"),
                             ("lt", "is less than"), ("lte", "is at most"), ("exists", "has a value"), ("empty", "is empty")], id: \.0) { Text($0.1).tag($0.0) }
                }
                if !["exists", "empty"].contains(rule["op"]?.text ?? "eq") {
                    TextField("Value", text: Binding(get: { rule["value"].map { ReviewWords.plain($0) } ?? "" }, set: { typed in
                        let compares = ["gt", "gte", "lt", "lte"].contains(rule["op"]?.text ?? "")
                        setRule("value", compares ? Double(typed).map(JSONValue.number) ?? .string(typed) : .string(typed))
                    }))
                }
                problem("rule")
            }
        }
    }

    private func setRule(_ key: String, _ value: JSONValue?) {
        var rule = step.fields["rule"]?.fields ?? [:]
        rule[key] = value
        set("rule", .object(rule))
    }

    @ViewBuilder
    private var wait: some View {
        let event = step.fields["event"]?.fields
        let texts = draft.steps.filter { $0.kind == "text" && draft.ancestors(of: stepId).contains($0.id) }
        Section("Wait for") {
            Picker("Wait for", selection: Binding(get: { event?["type"]?.text ?? "time" }, set: { next in
                draft.edit(step: stepId) {
                    $0["forSeconds"] = next == "time" ? .number(3600) : nil
                    switch next {
                    case "reply": $0["event"] = .object(["type": .string("reply"), "ofStep": .string(texts.first?.id ?? "")])
                    case "github_checks": $0["event"] = .object(["type": .string("github_checks"), "repo": .string(""), "ref": .string("")])
                    default: $0["event"] = nil
                    }
                }
            })) { Text("Some time").tag("time"); Text("A reply").tag("reply"); Text("GitHub checks").tag("github_checks") }
            if event == nil {
                let minutes = max(1, (step.fields["forSeconds"]?.whole ?? 3600) / 60)
                let choices = Array(Set([1, 5, 15, 30, 60, 120, 240, 480, 1440, 2880, 10080, minutes])).sorted()
                Picker("How long", selection: Binding(get: { minutes }, set: { set("forSeconds", .number(Double($0 * 60))) })) {
                    ForEach(choices, id: \.self) { Text(Self.length($0)).tag($0) }
                }
            } else if event?["type"]?.text == "reply" {
                if texts.isEmpty { hint("Add a \"Text someone\" step before this one first.") }
                Picker("To", selection: eventField("ofStep")) {
                    if texts.isEmpty { Text("No text yet").tag("") }
                    ForEach(texts) { Text($0.title).tag($0.id) }
                }
            } else {
                TextField("owner/name", text: eventField("repo")).textInputAutocapitalization(.never).autocorrectionDisabled()
                TextField("Branch or commit", text: eventField("ref")).textInputAutocapitalization(.never).autocorrectionDisabled()
            }
            problem("event", "forSeconds", "ofStep")
        }
    }

    private func eventField(_ key: String) -> Binding<String> {
        Binding(get: { step.fields["event"]?.fields?[key]?.text ?? "" }, set: { value in
            var event = step.fields["event"]?.fields ?? [:]
            event[key] = .string(value)
            set("event", .object(event))
        })
    }

    static func length(_ minutes: Int) -> String {
        if minutes % 1440 == 0 { return minutes == 1440 ? "1 day" : "\(minutes / 1440) days" }
        if minutes % 60 == 0 { return minutes == 60 ? "1 hour" : "\(minutes / 60) hours" }
        return minutes == 1 ? "1 minute" : "\(minutes) minutes"
    }

    @ViewBuilder
    private var ask: some View {
        let covered = draft.steps.filter { step.covers.contains($0.id) }
        let later = draft.steps.filter { next in
            (next.kind == "app" || next.kind == "iphone") && draft.ancestors(of: next.id).contains(stepId)
                && !draft.steps.contains { $0.kind == "ask" && $0.covers.contains(next.id) }
        }
        let back = draft.steps.filter { draft.ancestors(of: stepId).contains($0.id) && $0.kind != "ask" && $0.kind != "if" }
        Section("Your yes covers") {
            if covered.isEmpty {
                hint("Nothing yet, so this is a plain question. Yes goes on, no stops the run.")
                words("Shall I go on?", text("question", limit: 500, optional: true))
            }
            ForEach(covered) { next in
                HStack {
                    Label(next.title, systemImage: "checkmark")
                    Spacer()
                    if !FlowStep.sends(next.kind) {
                        Button("Take out") { set("covers", .array(step.covers.filter { $0 != next.id }.map(JSONValue.string))) }.font(.footnote)
                    }
                }
            }
            if !later.isEmpty {
                Menu("Cover another step") {
                    ForEach(later) { next in Button(next.title) { set("covers", .array((step.covers + [next.id]).map(JSONValue.string))) } }
                }
            }
            problem("covers", "question")
            if !covered.isEmpty { hint("You see everything in full before you say yes. Nothing goes out before that.") }
        }
        Section("If you don't answer") {
            Picker("If you don't answer", selection: text("ifNoAnswer")) { Text("Keep waiting").tag("wait"); Text("Stop").tag("stop") }.pickerStyle(.segmented)
            if step.fields["ifNoAnswer"]?.text == "stop" {
                Stepper("After \(step.fields["stopAfterHours"]?.whole ?? 72) hours", value: number("stopAfterHours", 72), in: 1...168)
            }
            if !covered.isEmpty, !back.isEmpty {
                Picker("If you send it back", selection: text("sendBackTo", optional: true)) {
                    Text("No send back").tag("")
                    ForEach(back) { Text("\($0.title) runs again with your note").tag($0.id) }
                }
                problem("sendBackTo")
            }
        }
    }

    private var writing: some View {
        Section("Draft") {
            Picker("What kind", selection: Binding(get: { step.fields["for"]?.text ?? "text" }, set: { next in
                draft.edit(step: stepId) { $0["for"] = .string(next); if next != "email" { $0["subject"] = nil } }
            })) { Text("Text").tag("text"); Text("Email").tag("email"); Text("Post").tag("post") }
            forEach()
            words("To", text("to", limit: 320))
            problem("to")
            if step.fields["for"]?.text == "email" { words("Subject", text("subject", limit: 200, optional: true)) }
            words("What it says", text("body"), lines: 3...12)
            problem("body")
            hint("A draft never sends. It waits in Allternit until you use it.")
        }
    }

    private var call: some View {
        Section("Call") {
            bot("Who calls", "fromBot")
            forEach(max: 10)
            words("Phone number", text("to"))
            problem("to")
            words("What the call is for", text("purpose", limit: 500), lines: 2...8)
            problem("purpose")
            Stepper("At most \(step.fields["maxMinutes"]?.whole ?? 5) minutes", value: number("maxMinutes", 5), in: 1...30)
            Picker("If nobody answers", selection: number("tries", 1)) { Text("Go on").tag(1); Text("Try once more").tag(2) }
            hint("You see who and why, and say yes before it calls. If a machine answers, it leaves a short message.")
        }
    }

    @ViewBuilder
    private var iphone: some View {
        let all = AutomationPhoneActions.shared
        let appId = step.fields["app"]?.text ?? "allternit"
        let own = step.fields["shortcut"] != nil
        let list = all.actions(appId)
        let action = list.first { $0.id == step.fields["action"]?.text }
        Section("On your iPhone") {
            Picker("Where", selection: Binding(get: { own ? "own" : appId }, set: { next in
                draft.edit(step: stepId) {
                    $0["params"] = nil
                    $0["app"] = .string(next == "own" ? "allternit" : next)
                    $0["action"] = next == "own" ? nil : .string("")
                    $0["shortcut"] = next == "own" ? .string("") : nil
                }
            })) {
                Text("On every iPhone").tag("allternit")
                Text("My own shortcut").tag("own")
                if appId != "allternit", !all.apps.contains(where: { $0.id == appId }) { Text(AutomationWords.appName(appId)).tag(appId) }
                ForEach(all.apps) { Text($0.name).tag($0.id) }
            }
            if own {
                TextField("Its name in Shortcuts", text: text("shortcut", limit: 80))
            } else {
                Picker("Action", selection: Binding(get: { step.fields["action"]?.text ?? "" }, set: { next in
                    let picked = list.first { $0.id == next }
                    let stock = step.title == "iPhone action" || step.title == action?.title
                    draft.edit(step: stepId) {
                        $0["action"] = .string(next)
                        $0["params"] = nil
                        if stock, let picked { $0["title"] = .string(String(picked.title.prefix(80))) }
                    }
                })) {
                    let now = step.fields["action"]?.text ?? ""
                    if now.isEmpty { Text("Pick an action").tag("") } else if action == nil { Text(now).tag(now) }
                    ForEach(list) { Text($0.title).tag($0.id) }
                }
            }
            problem("action", "app", "shortcut")
            let given = step.fields["params"]?.fields ?? [:]
            ForEach((action?.params ?? []) + given.keys.filter { !(action?.params.contains($0) ?? false) }.sorted(), id: \.self) { name in
                if name == "on" || given[name]?.flag != nil {
                    Toggle(ReviewWords.label(name), isOn: Binding(get: { given[name]?.flag ?? false }, set: { put(name, .bool($0), in: "params") }))
                } else {
                    entry(name, "params")
                }
            }
            problem("params")
            hint(own || !["read", "open"].contains(action?.kind ?? "") ? "It asks you first every time. Your iPhone has to be unlocked with Allternit open."
                 : "Runs when your iPhone is unlocked and Allternit is open. Until then it waits for you.")
        }
    }

    private var replay: some View {
        Group {
            Section("Recording") {
                Picker("Where you showed it", selection: text("source")) { Text("On my computer").tag("teach"); Text("On a phone").tag("phone_skill") }
                TextField("Id of the recording", text: text("skillId")).textInputAutocapitalization(.never).autocorrectionDisabled()
                problem("skillId")
                hint("Pick recordings by name on your computer. Steps that change something ask you first.")
            }
            values("What it is given", "inputs", hintWords: nil)
        }
    }

    // MARK: Named values

    private func put(_ name: String, _ value: JSONValue?, in key: String) {
        var given = step.fields[key]?.fields ?? [:]
        given[name] = value
        set(key, given.isEmpty && key != "args" ? nil : .object(given))
    }

    /// One value, kept in its own type. A list or an object is shown, not edited.
    @ViewBuilder
    private func entry(_ name: String, _ key: String) -> some View {
        let value = step.fields[key]?.fields?[name]
        VStack(alignment: .leading, spacing: 2) {
            Text(ReviewWords.label(name)).font(.caption).foregroundColor(Color("TextSecondary"))
            if value?.list != nil || value?.fields != nil {
                Text(ReviewWords.plain(value ?? .null)).font(.system(.footnote, design: .monospaced))
                hint("Change this one on your computer.")
            } else if let flag = value?.flag {
                Toggle(ReviewWords.label(name), isOn: Binding(get: { flag }, set: { put(name, .bool($0), in: key) })).labelsHidden()
            } else {
                let wasNumber: Bool = { if case .number? = value { return true }; return false }()
                words("Value", Binding(get: { value.map(ReviewWords.plain) ?? "" }, set: { typed in
                    put(name, wasNumber ? Double(typed).map(JSONValue.number) ?? .string(typed) : .string(typed), in: key)
                }))
            }
        }
    }

    private func values(_ title: String, _ key: String, hintWords: String?) -> some View {
        Section(title) {
            ForEach((step.fields[key]?.fields ?? [:]).keys.sorted(), id: \.self) { name in
                HStack {
                    entry(name, key)
                    Button { put(name, nil, in: key) } label: { Image(systemName: "xmark.circle.fill").frame(width: 32, height: 32) }
                        .buttonStyle(.plain).foregroundColor(Color("TextTertiary")).accessibilityLabel("Remove \(name)")
                }
            }
            HStack {
                TextField("Name of a value", text: $newValue).textInputAutocapitalization(.never).autocorrectionDisabled()
                Button("Add") {
                    let name = newValue.trimmingCharacters(in: .whitespaces)
                    if !name.isEmpty, step.fields[key]?.fields?[name] == nil { put(name, .string(""), in: key) }
                    newValue = ""
                }
                .disabled(newValue.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            problem(key)
            if let hintWords { hint(hintWords) }
        }
    }

    // MARK: What if it fails

    private var failChoice: Binding<String> {
        Binding(get: { step.fields["onFail"]?.fields?["do"]?.text ?? "stop" }, set: { next in
            var value: [String: JSONValue] = ["do": .string(next)]
            if next == "retry" { value["maxTries"] = .number(3) }
            set("onFail", next == "stop" ? nil : .object(value))
        })
    }

    private var failTries: Binding<Int> {
        Binding(get: { step.fields["onFail"]?.fields?["maxTries"]?.whole ?? 3 }, set: { next in
            var value = step.fields["onFail"]?.fields ?? [:]
            value["maxTries"] = .number(Double(next))
            set("onFail", .object(value))
        })
    }

    @ViewBuilder
    private var more: some View {
        if !["ask", "wait", "if", "all"].contains(step.kind) {
            let now = failChoice.wrappedValue
            let tries = failTries.wrappedValue
            Section("If it doesn't work") {
                Picker("If it doesn't work", selection: failChoice) {
                    if !FlowStep.sends(step.kind) || now == "retry" { Text("Try again").tag("retry") }
                    Text("Ask me").tag("ask")
                    Text("Stop").tag("stop")
                }
                if now == "retry" {
                    Stepper(tries == 1 ? "At most 1 try" : "At most \(tries) tries", value: failTries, in: 1...10)
                }
                problem("onFail")
            }
        }
    }

    /// Problems on fields this screen doesn't draw, so none is ever silent.
    @ViewBuilder
    private var leftovers: some View {
        let other = problems.filter { p in ["id", "after", "branch", "timeoutMinutes", "workdir", "outputFields"].contains { p.field.hasPrefix($0) } }
        if !other.isEmpty {
            Section { ForEach(Array(other.enumerated()), id: \.offset) { Text($1.message).font(.footnote).foregroundColor(Theme.statusError) } }
                .listRowBackground(Color("FillNeutral"))
        }
    }
}

extension ReviewWords {
    static func plain(_ value: JSONValue) -> String {
        switch value {
        case .string(let text): return text
        case .number(let number): return number == number.rounded() && abs(number) < 1e15 ? String(Int64(number)) : String(number)
        case .bool(let flag): return flag ? "Yes" : "No"
        case .null: return ""
        case .array, .object:
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
            return (try? encoder.encode(value)).map { String(decoding: $0, as: UTF8.self) } ?? ""
        }
    }
}

// MARK: - Text someone

/// From a bot's number or this person's own phone, to typed numbers or a chat.
private struct AutomationTextFields: View {
    @Binding var draft: FlowDefinition
    let stepId: String
    let words: (String, Binding<String>, ClosedRange<Int>) -> AnyView
    let bot: AnyView
    let forEach: AnyView
    let problems: [FlowProblem]

    @ObservedObject private var messages = MessagesSettingsModel.shared

    private var step: FlowStep { draft.step(stepId) ?? FlowStep(fields: [:]) }
    private var from: String { step.fields["from"]?.text ?? "bot_number" }
    private var isChat: Bool { step.fields["chatId"] != nil }
    private var numbers: [String] { step.fields["to"]?.list?.map { $0.text ?? "" } ?? [step.fields["to"]?.text ?? ""] }
    private var principal: String { "workflow:\(draft.id)" }

    private func put(_ list: [String]) {
        draft.edit(step: stepId) { $0["to"] = list.count == 1 ? .string(list[0]) : .array(list.map(JSONValue.string)) }
    }

    @ViewBuilder
    private func problem(_ keys: String...) -> some View {
        if let found = problems.first(where: { keys.contains($0.field) }) {
            Text(found.message).font(.footnote).foregroundColor(Theme.statusError)
        }
    }

    var body: some View {
        Section("From") {
            Picker("From", selection: Binding(get: { from }, set: { next in
                draft.edit(step: stepId) {
                    $0["from"] = .string(next)
                    $0["botId"] = next == "bot_number" ? .string("") : nil
                    if next != "my_iphone", $0["chatId"] != nil { $0["chatId"] = nil; $0["to"] = .string("") }
                }
            })) {
                Text("Bot's number").tag("bot_number")
                Text("My iPhone").tag("my_iphone")
                Text("My Android phone").tag("my_android")
            }
            if from == "bot_number" { bot }
            if from == "my_iphone", !DeviceAccessStore.shared.isAllowed(.messages) {
                note("Messages is switched off on this iPhone. Turn it on in Settings > Device Access.")
            }
        }
        Section("Who gets it") {
            if from == "my_iphone" {
                Picker("Who gets it", selection: Binding(get: { isChat }, set: { chat in
                    draft.edit(step: stepId) {
                        $0["to"] = chat ? nil : .string("")
                        $0["chatId"] = chat ? .string("") : nil
                        if chat { $0["forEach"] = nil }
                    }
                })) { Text("A number").tag(false); Text("A chat").tag(true) }.pickerStyle(.segmented)
            }
            if isChat { chat } else { typed }
            problem("to", "chatId")
        }
        .onAppear { if from == "my_iphone" { messages.reload() } }
        Section("Message") {
            words("What the text says", Binding(get: { step.fields["body"]?.text ?? "" }, set: { value in
                draft.edit(step: stepId) { $0["body"] = .string(String(value.prefix(from == "bot_number" ? 1600 : 4000))) }
            }), 3...12)
            problem("body")
            note("You read every text and say yes each time before it goes. " + (from == "bot_number"
                ? "It reaches people who have texted or called that number."
                : "Your \(from == "my_iphone" ? "iPhone" : "Android phone") sends it, so Allternit has to be open there."))
            if from == "my_iphone" {
                note("Messages access must be on in Settings > Device Access. Without the \(SendExecutor.sendShortcutName) shortcut, each text opens on this iPhone and you tap Send there too.")
                NavigationLink("Set up the shortcut") { MessagesShortcutSetupView() }
            }
        }
    }

    @ViewBuilder
    private var typed: some View {
        forEach
        ForEach(numbers.indices, id: \.self) { index in
            HStack {
                words("(612) 555-0141", Binding(get: { index < numbers.count ? numbers[index] : "" }, set: { value in
                    var list = numbers
                    guard index < list.count else { return }
                    list[index] = Self.e164(value)
                    put(list)
                }), 1...2)
                if numbers.count > 1 {
                    Button { put(numbers.enumerated().filter { $0.offset != index }.map(\.element)) } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain).foregroundColor(Color("TextTertiary")).accessibilityLabel("Remove number \(index + 1)")
                }
            }
        }
        if step.fields["forEach"] == nil, numbers.count < 25 { Button("Another person") { put(numbers + [""]) } }
    }

    /// Ten US digits, written any way, become +1…; anything else stays as typed.
    private static func e164(_ typed: String) -> String {
        guard !typed.contains("{"), !typed.contains(where: \.isLetter), !typed.hasPrefix("+") else { return typed }
        let digits = typed.filter { $0.isASCII && $0.isNumber }
        return digits.count == 10 && !digits.hasPrefix("1") && !digits.hasPrefix("0") ? "+1\(digits)" : typed
    }

    /// Chats imported on this iPhone. Sharing one with the task is its own tap,
    /// here on the iPhone (native bridge contract D4).
    @ViewBuilder
    private var chat: some View {
        let now = step.fields["chatId"]?.text ?? ""
        let chats = messages.conversations.filter { !$0.isGroup }
        if chats.isEmpty { note("No chats imported yet. Import them in Settings > Device Access > Messages on your iPhone, or use a number.") }
        Picker("Chat", selection: Binding(get: { now }, set: { next in draft.edit(step: stepId) { $0["chatId"] = .string(next) } })) {
            if now.isEmpty { Text("Pick a chat").tag("") } else if !chats.contains(where: { $0.id == now }) { Text("The chat picked before").tag(now) }
            ForEach(chats, id: \.id) { Text($0.title).tag($0.id) }
        }
        if !now.isEmpty, chats.contains(where: { $0.id == now }) {
            let grant = messages.grant(for: principal)
            if draft.id.isEmpty {
                note("Save the task, then open this step again to share the chat with it.")
            } else if grant?.canSend == true, grant.map({ messages.readableIds(for: $0).contains(now) }) == true {
                note("This chat is shared with this task.")
            } else {
                Button("Share this chat with this task") {
                    TaskNames.remember([draft.id: draft.name])
                    messages.setChat(now, allowed: true, for: principal)
                    messages.setCanSend(true, for: principal)
                }
                note("The task can then read this chat and ask to text it. You still say yes to every text.")
            }
        }
    }

    private func note(_ words: String) -> some View {
        Text(words).font(.footnote).foregroundColor(Color("TextSecondary"))
    }
}
