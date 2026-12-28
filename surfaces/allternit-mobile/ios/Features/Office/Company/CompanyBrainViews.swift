import SwiftUI
import UniformTypeIdentifiers

// MARK: - Company brain

struct CompanyBrainView: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var query = ""
    @State private var question = ""
    @State private var busy = false
    @State private var reply: Reply?
    @State private var bad: String?
    @State private var isAdding = false
    @EnvironmentObject private var navigator: BotNavigator

    private enum Reply { case none, found(String, [String]) }

    var body: some View {
        let brain = store.brain
        let things = brain.things.filter { t in
            query.isEmpty || ([t.name, t.type] + t.facts.map(\.text)).contains { $0.localizedCaseInsensitiveContains(query) }
        }
        List {
            if query.isEmpty { asking(brain) }
            ForEach(kinds(things), id: \.self) { kind in
                Section(kind) {
                    ForEach(things.filter { $0.type == kind }) { thing in
                        CompanyLink(to: .company(.thing(thing.id)), title: thing.name, detail: thing.facts.first?.text ?? "No facts yet",
                                    trailing: thing.facts.count > 1 ? "\(thing.facts.count)" : nil) { CompanyIcon(name: thing.id == brain.home ? "building.2" : "circle.hexagongrid") }
                    }
                }
            }
            if things.isEmpty, !query.isEmpty { CompanyNote("Nothing by that name.").companyRow() }
            if query.isEmpty, store.docs.isEmpty, brain.things.count <= 1 {
                CompanyEmpty(art: .memory, title: "Your company brain is empty", message: "It learns from the files you add, and your bots use what it knows.",
                             actionTitle: "Add files", action: { navigator.open(.company(.documents)) })
            }
            if query.isEmpty {
                Section { CompanyLink(to: .company(.ontology), title: "Types and relationships", detail: "The words every bot uses") { CompanyIcon(name: "point.3.connected.trianglepath.dotted") } }
            }
        }
        .companyList("Company brain")
        .searchable(text: $query, prompt: "Search the company brain")
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button { isAdding = true } label: { Image(systemName: "plus") }.accessibilityLabel("Add something")
            }
        }
        .sheet(isPresented: $isAdding) { CompanyAddThing() }
    }

    private func kinds(_ things: [CompanyThing]) -> [String] {
        var seen = Set<String>()
        return things.map(\.type).filter { seen.insert($0).inserted }
    }

    private func asking(_ brain: CompanyBrain) -> some View {
        Section {
            HStack(spacing: 10) {
                TextField("Ask a question", text: $question, axis: .vertical)
                    .accessibilityLabel("Ask the company brain")
                    .disabled(busy)
                Button(busy ? "Looking" : "Ask", action: ask)
                    .buttonStyle(.borderless)
                    .font(.body.weight(.semibold))
                    .disabled(busy || question.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            .frame(minHeight: 36)
            .companyRow()
            switch reply {
            case .found(let answer, let used)?:
                Text(answer).foregroundStyle(Color("TextPrimary")).textSelection(.enabled).companyRow()
                ForEach(used.compactMap(brain.thing)) { thing in
                    CompanyLink(to: .company(.thing(thing.id)), title: thing.name, detail: thing.type) { CompanyIcon(name: "link") }
                }
            case Reply.none?: Text("Nothing saved answers that yet. Add a document or a fact.").companyRow()
            case nil: EmptyView()
            }
        } footer: {
            if let bad { Text(bad).foregroundStyle(Theme.statusError) } else { Text("Answers come only from what is saved here, and use your Allternit model use.") }
        }
    }

    private func ask() {
        (busy, bad, reply) = (true, nil, nil)
        let asked = question.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            defer { busy = false }
            do {
                reply = try await store.ask(asked).map { Reply.found($0.answer, $0.used) } ?? Reply.none
                Haptics.soft()
            } catch { bad = CompanyProblem.text(error) }
        }
    }
}

private struct CompanyAddThing: View {
    @ObservedObject private var store = CompanyStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var type = ""
    @State private var fact = ""

    var body: some View {
        let known = store.brain.things.first { $0.name.lowercased() == trim(name).lowercased() }
        NavigationStack {
            List {
                Section {
                    TextField("Name, like Harbor Cafe", text: $name).accessibilityLabel("Name").companyRow()
                    if known == nil {
                        TextField("Type, like Customer", text: $type).accessibilityLabel("Type").companyRow()
                        Menu("Pick a type") { ForEach(store.brain.kinds.filter { $0.name != "Company" }) { kind in Button(kind.name) { type = kind.name } } }.companyRow()
                    }
                    TextField("What to remember about it", text: $fact, axis: .vertical).companyRow()
                } footer: { if let known { Text("\(known.name) is already here. The fact is added to it.") } }
            }
            .companyList("Add something")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Add") {
                        store.addThing(trim(name), type: known?.type ?? (trim(type).isEmpty ? "Thing" : trim(type)), fact: trim(fact).isEmpty ? nil : trim(fact))
                        Haptics.success()
                        dismiss()
                    }
                    .disabled(trim(name).isEmpty || (known != nil && trim(fact).isEmpty))
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func trim(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }
}

struct CompanyThingView: View {
    /// Its name outside its own brain, as 3D and the links here use it.
    let name: String
    @ObservedObject private var store = CompanyStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var how = ""
    @State private var to = ""

    var body: some View {
        let at = store.find(name), brain = store.brain(at?.key ?? "")
        if let at, let thing = brain.thing(at.id) {
            List {
                Section(thing.type) {
                    ForEach(thing.facts) { fact in
                        CompanyField(label: fact.source.isEmpty ? "Fact" : fact.source, value: fact.text) { store.editFact(fact.id, of: at.id, to: $0, in: at.key); return true }
                    }
                    CompanyAddLine(label: "Add a fact", placeholder: "Open on Sundays") { store.addFact($0, to: at.id, in: at.key) }
                }
                connections(brain, thing, in: at.key)
                if at.id != brain.home {
                    Section {
                        Button("Remove \(thing.name)", role: .destructive) {
                            dismiss()
                            store.removeThing(at.id, in: at.key)
                        }
                        .companyRow()
                    }
                }
            }
            .companyList(thing.name)
        } else {
            FriendlyStateView(style: .empty, icon: "circle.hexagongrid", title: "This is not here any more")
        }
    }

    private func connections(_ brain: CompanyBrain, _ thing: CompanyThing, in key: String) -> some View {
        let id = thing.id
        return Section("Connected to") {
            ForEach(brain.links.filter { $0.from == id || $0.to == id }, id: \.self) { link in
                let other = link.from == id ? link.to : link.from
                CompanyLink(to: .company(.thing(store.outside(other, in: key))), title: brain.thing(other)?.name ?? "Something removed",
                            detail: link.from == id ? "\(thing.name) \(link.label) it" : "It \(link.label) \(thing.name)") { CompanyIcon(name: "link") }
            }
            if brain.things.count > 1 {
                TextField("How they connect: uses, owns, pays", text: $how).accessibilityLabel("How they connect").companyRow()
                Picker("Connect to", selection: $to) {
                    Text("Choose").tag("")
                    ForEach(brain.things.filter { $0.id != id }) { Text($0.name).tag($0.id) }
                }
                .companyRow()
                Button("Connect") {
                    Haptics.light()
                    store.connect(id, how.trimmingCharacters(in: .whitespacesAndNewlines), to, in: key)
                    (how, to) = ("", "")
                }
                .disabled(to.isEmpty || how.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .companyRow()
            }
        }
    }
}

struct CompanyOntologyView: View {
    @ObservedObject private var store = CompanyStore.shared
    var body: some View {
        let brain = store.brain
        List {
            Section("Types") {
                ForEach(brain.kinds) { kind in
                    HStack {
                        CompanyText(title: kind.name, detail: kind.fields.joined(separator: ", "))
                        Spacer(minLength: 8)
                        Text("\(brain.things.filter { $0.type == kind.name }.count)").foregroundStyle(Color("TextSecondary"))
                    }
                    .companyRow()
                }
            }
            if !brain.relations.isEmpty {
                Section("It reads like this") { ForEach(brain.relations, id: \.self) { Text($0.joined(separator: " ")).companyRow() } }
            }
        }
        .companyList("Types")
    }
}

// MARK: - Documents

struct CompanyDocumentsView: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var query = ""
    @State private var isPicking = false

    var body: some View {
        let docs = store.docs.filter { d in query.isEmpty || ([d.name] + d.parts.map(\.text)).contains { $0.localizedCaseInsensitiveContains(query) } }
        List {
            if store.reading { HStack(spacing: 10) { ProgressView(); Text("Reading your files") }.companyRow() }
            if store.docs.isEmpty, !store.reading {
                CompanyEmpty(art: .sheets, title: "Add your first files", message: "Price lists, rules, how you do things.",
                             actionTitle: "Add files", action: { isPicking = true })
            }
            Section {
                ForEach(docs) { doc in
                    CompanyLink(to: .company(.document(doc.id)), title: doc.name, detail: [doc.added, "\(companyCount(doc.learned, "fact")) learned"].filter { !$0.isEmpty }.joined(separator: ". ")) { CompanyIcon(name: "doc.text") }
                }
                if docs.isEmpty, !query.isEmpty { CompanyNote("No documents match.").companyRow() }
            }
            Section { CompanyLink(to: .company(.reading), title: "How it reads", detail: "What it reads and what it leaves out") { CompanyIcon(name: "slider.horizontal.3") } }
        }
        .companyList("Documents")
        .searchable(text: $query, prompt: "Search documents")
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button { isPicking = true } label: { Image(systemName: "plus") }.accessibilityLabel("Add files").disabled(store.reading)
            }
        }
        .companyFiles($isPicking) { urls in Task { await store.addDocs(urls) } }
    }
}

extension View {
    /// The system file picker. Any file can be picked; one with no words is told by name.
    func companyFiles(_ isPresented: Binding<Bool>, onPick: @escaping ([URL]) -> Void) -> some View {
        fileImporter(isPresented: isPresented, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls): if !urls.isEmpty { onPick(urls) }
            case .failure: CompanyStore.shared.problem = "Those files could not be opened. Try again."
            }
        }
    }
}

struct CompanyDocumentView: View {
    let id: String
    @ObservedObject private var store = CompanyStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var found: [CompanyModel.Found]?
    @State private var skipped: Set<String> = []
    @State private var busy = false
    @State private var bad: String?

    var body: some View {
        if let doc = store.docs.first(where: { $0.id == id }) {
            let brain = store.brain
            List {
                facts(doc)
                ForEach(doc.parts) { part in
                    if !part.facts.isEmpty {
                        Section("What it learned") {
                            ForEach(part.facts, id: \.self) { fact in
                                if let thing = brain.thing(fact.thing) {
                                    CompanyLink(to: .company(.thing(thing.id)), title: fact.text, detail: thing.name) { EmptyView() }
                                } else {
                                    Text(fact.text).companyRow()
                                }
                            }
                        }
                    }
                    Section(part.title) { Text(part.text).font(.callout).textSelection(.enabled).companyRow() }
                }
                Section {
                    Button("Remove it", role: .destructive) {
                        dismiss()
                        store.removeDoc(id)
                    }
                    .companyRow()
                } footer: { Text("The facts it taught stay in the company brain.") }
            }
            .companyList(doc.name)
        } else {
            FriendlyStateView(style: .empty, icon: "doc.text", title: "This document is not here any more")
        }
    }

    /// Looks for facts, shows them, and saves only the ones you keep.
    private func facts(_ doc: CompanyDoc) -> some View {
        Section {
            if let found, !found.isEmpty {
                ForEach(found) { fact in
                    Toggle(isOn: Binding(get: { !skipped.contains(fact.id) }, set: { if $0 { skipped.remove(fact.id) } else { skipped.insert(fact.id) } })) {
                        CompanyText(title: fact.fact, detail: "\(fact.thing), \(fact.type)")
                    }
                    .companyRow()
                }
                let keep = found.filter { !skipped.contains($0.id) }
                Button("Add \(keep.count)") {
                    store.addFacts(keep, from: id)
                    Haptics.success()
                    self.found = nil
                }
                .fontWeight(.semibold)
                .disabled(keep.isEmpty)
                .companyRow()
                Button("Not now") { self.found = nil }.companyRow()
            } else {
                if found != nil { Text("It found no clear facts in this one.").companyRow() }
                Button(busy ? "Reading it" : "Find the facts", action: look).fontWeight(.semibold).disabled(busy).companyRow()
            }
        } header: { Text(found.map { $0.isEmpty ? "" : "It found \(companyCount($0.count, "fact"))" } ?? "") } footer: {
            if let bad { Text(bad).foregroundStyle(Theme.statusError) } else if found == nil {
                Text(doc.learned > 0 ? "Look again for facts it has not saved." : "Find the facts in this and add them to the company brain. You check them first. It uses your Allternit model use.")
            }
        }
    }

    private func look() {
        (busy, bad) = (true, nil)
        Task {
            defer { busy = false }
            do { (found, skipped) = (try await store.findFacts(id), []) } catch { bad = CompanyProblem.text(error) }
        }
    }
}

struct CompanyReadingView: View {
    var body: some View {
        List {
            Section("What it reads") { Text("The words in PDF, Word, text, spreadsheet and code files. Pictures, sound and video are not read.").companyRow() }
            CompanyLeaveOut()
        }
        .companyList("How it reads")
    }
}

struct CompanyLeaveOut: View {
    @ObservedObject private var store = CompanyStore.shared
    private static let kinds = [("bank", "Bank and card numbers"), ("id", "ID numbers"), ("pay", "Salaries"), ("health", "Health details")]

    var body: some View {
        Section {
            ForEach(Self.kinds, id: \.0) { id, name in
                Toggle(name, isOn: Binding(get: { store.leaveOut.contains(id) }, set: { store.setLeaveOut(id, $0) })).companyRow()
            }
            LabeledContent("Passwords and keys", value: "Always").companyRow()
        } header: { Text("What it leaves out") } footer: {
            Text("It takes these out by their usual pattern before a file is saved. It can miss one, so check a file with private details before you add it.")
        }
    }
}
