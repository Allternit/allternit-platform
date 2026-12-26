import SwiftUI

/// Models tab surface (rail item `.models`). Two segments, no new rail tab:
///
/// - **Catalog**: Freeweights models as identity faces with the one fit
///   function's label for this iPhone, and the detail sheet with Download.
/// - **On this iPhone**: running model, engines, downloads in progress,
///   downloaded models (Run / Remove) and the memory budget in plain words.
///
/// Provider status and the default model (`ModelManagementListContent`)
/// open from the header's sliders button, so nothing that was here is lost.
struct ModelsTabView: View {
    @Binding var isSidebarOpen: Bool

    enum Segment: String, CaseIterable, Identifiable {
        case catalog = "Catalog"
        case device = "On this iPhone"
        var id: String { rawValue }
    }

    @EnvironmentObject private var modeStore: AppModeStore
    @StateObject private var browse = FreeweightsBrowseStore()
    @AppStorage("allternit-models-segment") private var segment: Segment = .catalog
    @AppStorage("allternit-models-catalog-face") private var face = "grid"
    @State private var isProvidersPresented = false
    @State private var searching = false
    @State private var filterOpen = false

    private var segmentPicker: some View {
        Picker("Models view", selection: $segment) {
            ForEach(Segment.allCases) { Text($0.rawValue).tag($0) }
        }
        .pickerStyle(.segmented)
    }

    var body: some View {
        ZStack(alignment: .bottom) {
            NavigationStack {
                Group {
                    switch segment {
                    case .catalog:
                        FreeweightsCatalogView(store: browse, face: $face, top: AnyView(segmentPicker))
                            .phoneTopSearch(active: $searching, query: $browse.query, placeholder: "Search Freeweights")
                    case .device:
                        OnThisIPhoneView(onBrowse: { segment = .catalog }, onRun: openChat, top: AnyView(segmentPicker))
                    }
                }
                .background(Color("BgPrimary").ignoresSafeArea())
                // The docked title sits between the menu button and the three-icon capsule.
                .phoneToolbarDock(icons: 3)
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) {
                        // Tap opens the drawer; hold fans the modes out (step 24).
                        PhoneMenuButton(round: true, onOpen: {
                            withAnimation(.spring(response: 0.35, dampingFraction: 0.86, blendDuration: 0)) { isSidebarOpen.toggle() }
                        })
                    }
                    ToolbarItem(placement: .topBarTrailing) {
                        // Search · Filter · Layout (one cycling button).
                        HStack(spacing: 8) {
                            if segment == .catalog {
                                Button {
                                    Haptics.light()
                                    filterOpen = false
                                    searching = true
                                } label: {
                                    Image(systemName: "magnifyingglass")
                                        .font(.system(size: 17))
                                        .foregroundColor(Color("TextPrimary"))
                                        .frame(width: 44, height: 44)
                                        .contentShape(Circle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("Search Freeweights")
                            }
                            PhoneFilterSlotButton(open: $filterOpen, dot: segment == .catalog && browse.filter != .fits,
                                                  accessibilityLabelText: "Filter and options")
                            if segment == .catalog {
                                PhoneViewButton(raw: $face, fallback: .grid, options: [.grid, .list, .deck])
                                    .frame(width: 44, height: 44)
                            }
                        }
                    }
                }
                .freeweightsDetailSheet(browse)
                .sheet(isPresented: $isProvidersPresented) {
                    NavigationStack {
                        ModelManagementView()
                            .toolbar {
                                ToolbarItem(placement: .topBarTrailing) { Button("Done") { isProvidersPresented = false } }
                            }
                    }
                }
            }
            if !(searching || !browse.query.isEmpty) {
                PhoneFilterMenu(open: $filterOpen, dot: segment == .catalog && browse.filter != .fits,
                                accessibilityLabelText: "Filter and options", inHeader: true) { filterMenuRows }
            }
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .onAppear { browse.onRun = openChat }
        .task {
            #if DEBUG
            if let s = UserDefaults.standard.string(forKey: "models-segment") { segment = s == "device" ? .device : .catalog }
            #endif
        }
    }

    @ViewBuilder
    private var filterMenuRows: some View {
        if segment == .catalog {
            PhoneFilterGroupTitle(title: "Show")
            PhoneFilterRow(title: "Fits this iPhone", icon: "iphone", selected: browse.filter == .fits) { browse.filter = .fits }
            PhoneFilterRow(title: "Everything", icon: "square.grid.2x2", selected: browse.filter == .everything) { browse.filter = .everything }
            PhoneFilterRow(title: "Phone collection", icon: "tray.full", selected: browse.filter == .phone) { browse.filter = .phone }
        }
        PhoneFilterGroupTitle(title: "Models")
        PhoneFilterRow(title: "Providers and default model", icon: "slider.horizontal.3", selected: false) { isProvidersPresented = true }
        PhoneFilterRow(title: "Refresh models", icon: "arrow.clockwise", selected: false) {
            Task { await browse.reload() }
            OnDeviceRuntime.shared.refreshInstalls()
        }
    }

    /// Run: the model is already selected; switch to a fresh chat.
    private func openChat(_ id: String) {
        ModelStore.shared.userSelectedModel(id)
        modeStore.selectBarItem(.chats)
        NotificationCenter.default.post(name: .shellNewChat, object: nil)
    }
}

// MARK: - Catalog segment

/// Freeweights models as identity faces (grid, the default; deck) or rows, each
/// with this iPhone's fit label. Chips: Fits this iPhone · Everything ·
/// Phone collection. Works signed out and offline (last copy on disk).
struct FreeweightsCatalogView: View {
    @ObservedObject var store: FreeweightsBrowseStore
    @ObservedObject private var rt = OnDeviceRuntime.shared
    @Binding var face: String
    /// The Catalog / On this iPhone picker, drawn under the title.
    var top: AnyView = AnyView(EmptyView())
    @State private var maker: String?

    var body: some View {
        let all = store.filter == .everything ? store.results.map(\.id) : store.localIds
        let makers = Self.makers(all)
        // A filter can take the picked maker's last model away; then every maker shows.
        let shownMaker = makers.contains { $0.id == maker } ? maker : nil
        let ids = shownMaker.map { m in all.filter { Self.maker(of: $0) == m } } ?? all
        PolishedTabPage(
            title: "Freeweights",
            description: "Open-weights models with checked licenses. Download one to this iPhone, or send a pull to your computer.",
            taller: true,
            introKey: .freeweights,
            hero: { FreeweightsIntroHero() }
        ) {
            top
            chips
            if makers.count > 1 { makerTabs(makers, total: all.count, picked: shownMaker) }
            content(ids)
        }
        .refreshable { await store.reload() }
        .task {
            #if DEBUG
            if let f = UserDefaults.standard.string(forKey: "fw-filter"), let filter = FreeweightsBrowseStore.Filter.allCases.first(where: { "\($0)" == f }) { store.filter = filter }
            #endif
            await store.loadIfNeeded()
            #if DEBUG
            if let id = UserDefaults.standard.string(forKey: "fw-detail"), store.selected == nil { store.selected = store.summary(for: id) }
            #endif
        }
    }

    private static func maker(of id: String) -> String {
        id.split(separator: "/").first.map(String.init) ?? ""
    }

    /// Who publishes the models in a list, most models first (web `makersOf`).
    private static func makers(_ ids: [String]) -> [(id: String, count: Int)] {
        Dictionary(grouping: ids, by: maker(of:))
            .filter { !$0.key.isEmpty }
            .map { (id: $0.key, count: $0.value.count) }
            .sorted { $0.count != $1.count ? $0.count > $1.count : $0.id < $1.id }
    }

    /// One tab per maker with its logo, the picked one underlined (web `MakerTabs`).
    private func makerTabs(_ makers: [(id: String, count: Int)], total: Int, picked: String?) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            LazyHStack(spacing: 4) {
                makerTab(nil, name: "All", count: total, picked: picked)
                ForEach(makers, id: \.id) { makerTab($0.id, name: $0.id, count: $0.count, picked: picked) }
            }
        }
        .frame(height: 48)
        .overlay(alignment: .bottom) { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
        .accessibilityLabel("Made by")
    }

    private func makerTab(_ id: String?, name: String, count: Int, picked: String?) -> some View {
        let on = id == picked
        return Button { maker = id } label: {
            HStack(spacing: 8) {
                if let id {
                    AsyncImage(url: URL(string: "https://freeweights.allternit.com/assets/orgs/\(id).png")) { phase in
                        if case .success(let image) = phase {
                            image.resizable().scaledToFit()
                        } else {
                            Text(String(id.prefix(1)).uppercased())
                                .font(.system(size: 10, weight: .semibold))
                                .foregroundColor(Color("TextSecondary"))
                                .frame(width: 20, height: 20)
                                .background(RoundedRectangle(cornerRadius: 5).fill(Color("FillNeutral")))
                        }
                    }
                    .frame(width: 20, height: 20)
                    .accessibilityHidden(true)
                }
                VStack(alignment: .leading, spacing: 1) {
                    Text(name).font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color(on ? "TextPrimary" : "TextSecondary"))
                    Text(count == 1 ? "1 model" : "\(count) models").font(.system(size: 11))
                        .foregroundColor(Color("TextSecondary"))
                }
                .lineLimit(1)
            }
            .padding(.horizontal, 10)
            .frame(height: 48)
            .overlay(alignment: .bottom) { Rectangle().fill(on ? Color("TextPrimary") : .clear).frame(height: 2) }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? [.isSelected] : [])
    }

    /// One wrapping row: never cut off at the edge.
    private var chips: some View {
        ProjectChipWrap(spacing: 6) {
            ForEach(FreeweightsBrowseStore.Filter.allCases) { f in
                Button { store.filter = f } label: {
                    Text(f.rawValue)
                        .font(.system(size: 13, weight: .medium))
                        .padding(.horizontal, 12).padding(.vertical, 6)
                        .foregroundColor(store.filter == f ? Color("BgPrimary") : Color("TextPrimary"))
                        .background(store.filter == f ? Color("TextPrimary") : Color("FillNeutral"), in: Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(store.filter == f ? [.isSelected] : [])
            }
        }
    }

    @ViewBuilder
    private func content(_ ids: [String]) -> some View {
        let waitingForIndex = store.filter != .everything && store.deviceIndex == nil
        if store.isLoading && (store.filter == .everything ? store.results.isEmpty : store.catalog.isEmpty) {
            ProgressView("Loading the catalog").frame(maxWidth: .infinity).padding(.top, 40)
        } else if store.downReason != nil, store.catalog.isEmpty, store.results.isEmpty {
            FriendlyInlineStateView(
                style: .offline, icon: "wifi.slash",
                title: "Freeweights is not answering",
                message: "The catalog couldn't be reached and there is no copy on this iPhone yet. Check your connection, then try again.",
                actionTitle: "Retry", action: { Task { await store.reload() } })
            .padding(.top, 20)
        } else if waitingForIndex && store.hasLoaded {
            FriendlyInlineStateView(
                style: .offline, icon: "iphone.slash",
                title: "Fit data didn't load",
                message: "Freeweights didn't send the list of builds, so this iPhone can't tell what fits. Everything still shows the catalog.",
                actionTitle: "Show everything", action: { store.filter = .everything })
            .padding(.top, 20)
        } else if store.hasLoaded && ids.isEmpty {
            FriendlyInlineStateView(
                style: .empty,
                title: store.query.isEmpty ? "Nothing here yet" : "No models match \u{201C}\(store.query)\u{201D}",
                message: store.filter == .fits ? "Try Everything, or a family name like qwen, gemma or smollm." : "Try a family name like qwen, gemma or deepseek.",
                art: .sheets)
            .padding(.top, 20)
        } else {
            budgetLine
            let shown = store.filter == .everything ? ids : Array(ids.prefix(store.localLimit))
            if face == "deck" {
                deck(shown)
            } else if face == "list" {
                VStack(spacing: 0) {
                    ForEach(shown, id: \.self) { id in
                        listRow(id)
                        if id != shown.last { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
                    }
                }
            } else {
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 10, alignment: .top), GridItem(.flexible(), spacing: 10, alignment: .top)], spacing: 14) {
                    ForEach(shown, id: \.self) { id in tile(id) }
                }
            }
            more(total: ids.count, shown: shown.count)
            if let age = store.staleAge {
                Text("Offline copy from \(FreeweightsSection.ageText(age)). Pull to refresh.")
                    .font(.caption).foregroundColor(Color("TextSecondary"))
            }
        }
    }

    private var budgetLine: some View {
        Text("This iPhone can give a model up to \(FwText.deviceSize(rt.budget.fastBytes)) of memory.")
            .font(.system(size: 12))
            .foregroundColor(Color("TextSecondary"))
    }

    private func faceModel(_ id: String, _ fit: FitResult) -> FwFaceModel {
        let row = store.catalog[id]
        return FwFaceModel(summary: store.results.first { $0.id == id } ?? store.summary(for: id), row: row, id: id,
                           sizeBytes: fit.quant?.size ?? store.quants(id)?.map(\.size).min(),
                           formats: fit.quant.map { [$0.format] })
    }

    private func tile(_ id: String) -> some View {
        let fit = store.fit(id)
        return Button { store.selected = store.summary(for: id) } label: {
            VStack(alignment: .leading, spacing: 6) {
                FwIdentityFace(model: faceModel(id, fit), compact: true)
                FitLabel(fit: fit)
            }
        }
        .buttonStyle(.plain)
        .accessibilityHint("Opens the model, its builds and Download")
    }

    /// Deck: large identity faces in one vertical scroll, fit label under each.
    private func deck(_ ids: [String]) -> some View {
        VerticalDeck(ids: ids) { id in
            let fit = store.fit(id)
            Button { store.selected = store.summary(for: id) } label: {
                VStack(alignment: .leading, spacing: 10) {
                    FwIdentityFace(model: faceModel(id, fit))
                    FitLabel(fit: fit)
                }
            }
            .buttonStyle(.plain)
            .accessibilityHint("Opens the model, its builds and Download")
        }
    }

    private func listRow(_ id: String) -> some View {
        let fit = store.fit(id)
        let m = faceModel(id, fit)
        return Button { store.selected = store.summary(for: id) } label: {
            HStack(spacing: 12) {
                FwDotWord(text: m.mono, height: 16)
                    .foregroundColor(Color("TextPrimary"))
                    .frame(width: 44, height: 44)
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color("TextPrimary"), lineWidth: 1.5))
                VStack(alignment: .leading, spacing: 3) {
                    Text(m.name).font(.system(size: 15, weight: .medium)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                    Text([FwText.params(m.params).map { "\($0) params" }, id.split(separator: "/").first.map(String.init)].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 11.5, design: .monospaced)).foregroundColor(Color("TextSecondary")).lineLimit(1)
                    FitLabel(fit: fit)
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold)).foregroundColor(Color("TextTertiary"))
            }
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder
    private func more(total: Int, shown: Int) -> some View {
        let hasMore = store.filter == .everything ? store.nextCursor != nil : total > shown
        if hasMore {
            Button {
                if store.filter == .everything { Task { await store.loadMore() } } else { store.localLimit += FreeweightsBrowseStore.localPage }
            } label: {
                HStack {
                    Text(store.filter == .everything ? "Show more" : "Show more (\(total - shown) left)").font(.subheadline.weight(.medium))
                    if store.isLoadingMore { ProgressView().padding(.leading, 4) }
                }
                .frame(maxWidth: .infinity).padding(.vertical, 10)
            }
            .disabled(store.isLoadingMore)
        }
    }
}

// MARK: - On this iPhone segment

/// What runs here: the loaded model and the memory budget, the engines,
/// downloads in progress, and downloaded models with Run and Remove.
/// Everything here works offline and signed out.
struct OnThisIPhoneView: View {
    var onBrowse: () -> Void
    var onRun: (String) -> Void
    /// The Catalog / On this iPhone picker, first row under the nav bar.
    var top: AnyView = AnyView(EmptyView())

    @ObservedObject private var rt = OnDeviceRuntime.shared
    @ObservedObject private var downloads = OnDeviceDownloads.shared
    @State private var confirmRemove: OnDeviceInstall?

    var body: some View {
        List {
            Section { top.listRowBackground(Color.clear).listRowInsets(EdgeInsets(top: 0, leading: 0, bottom: 0, trailing: 0)) }
            memorySection
            enginesSection
            if !downloads.active.isEmpty || !downloads.errors.isEmpty { downloadsSection }
            downloadedSection
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Color("BgPrimary"))
        .navigationTitle("Freeweights")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { rt.refreshInstalls() }
        .confirmationDialog("Remove this model from your iPhone?", isPresented: Binding(get: { confirmRemove != nil }, set: { if !$0 { confirmRemove = nil } }), titleVisibility: .visible, presenting: confirmRemove) { i in
            Button(holdTitle: "Remove \(FwText.deviceSize(Double(i.sizeBytes)))", role: .destructive) { Task { await rt.delete(i) } }
        } message: { _ in Text("You can download it again from the catalog.") }
    }

    private func short(_ id: String) -> String { id.split(separator: "/").last.map(String.init) ?? id }

    // Running now + the budget in plain words.
    private var memorySection: some View {
        Section {
            if let l = rt.loaded {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(l.install.map { short($0.modelId) } ?? "Apple Intelligence").font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                        Text(runningDetail(l)).font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                    }
                    Spacer()
                    Button("Stop") { Task { await rt.unload(reason: "stopped by user") } }.buttonStyle(.borderless)
                }
            }
            let used = Double(rt.loaded.map { $0.memBytes > 0 ? $0.memBytes : ($0.install?.sizeBytes ?? 0) } ?? 0)
            VStack(alignment: .leading, spacing: 6) {
                ProgressView(value: min(1, used / max(1, rt.budget.fastBytes)))
                    .tint(Color("TextPrimary"))
                Text(rt.loaded == nil
                     ? "Nothing is loaded. Allternit can give a model up to \(FwText.deviceSize(rt.budget.fastBytes)) of memory on this iPhone."
                     : "\(FwText.deviceSize(used)) of \(FwText.deviceSize(rt.budget.fastBytes)) this app can use for models")
                    .font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.vertical, 2)
            .accessibilityElement(children: .combine)
        } header: {
            Text(rt.loaded == nil ? "Memory" : "Running now")
        } footer: {
            Text("Models unload when Allternit goes to the background, on a low-memory warning, and after 5 idle minutes.")
        }
    }

    private func runningDetail(_ l: OnDeviceRuntime.Loaded) -> String {
        var parts = [l.engine == .mlx ? "MLX" : l.engine == .llamaCpp ? "llama.cpp" : "Built in"]
        if let s = rt.lastStats, s.tokensPerSecond > 0 { parts.append(String(format: "%.0f tok/s", s.tokensPerSecond)) }
        parts.append("unloads in the background")
        return parts.joined(separator: " · ")
    }

    private var enginesSection: some View {
        Section("Engines") {
            ForEach(rt.runtimes) { r in
                HStack {
                    Circle().fill(r.state == .ready ? Theme.statusSuccess : r.state == .off ? Theme.statusWarning : Color("TextTertiary"))
                        .frame(width: 7, height: 7)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(engineName(r)).font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                        Text(r.note ?? engineDetail(r)).font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                    }
                    Spacer()
                    if r.id == .appleFM, r.state == .ready {
                        Button("Use") { ModelStore.shared.userSelectedModel(OnDeviceModelId.appleFM); onRun(OnDeviceModelId.appleFM) }
                            .buttonStyle(.borderless)
                    }
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    private func engineName(_ r: DeviceRuntime) -> String {
        switch r.id {
        case .iosMLX: return "MLX"
        case .iosLlama: return "llama.cpp"
        case .appleFM: return "Apple Intelligence"
        default: return r.engine
        }
    }

    private func engineDetail(_ r: DeviceRuntime) -> String {
        switch r.id {
        case .iosMLX: return "Metal · fastest for MLX models"
        case .iosLlama: return "Metal · runs GGUF models"
        case .appleFM: return "Built in · no download"
        default: return r.version ?? ""
        }
    }

    private var downloadsSection: some View {
        Section("Downloads") {
            ForEach(Array(downloads.active.union(downloads.errors.keys)).sorted(), id: \.self) { key in
                let parts = key.split(separator: "#").map(String.init)
                let p = rt.progress[key]
                HStack {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("\(short(parts.first ?? key)) · \(parts.last ?? "")").font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                        if let error = downloads.errors[key] {
                            Text(error).font(.system(size: 12)).foregroundColor(Theme.statusError)
                        } else {
                            ProgressView(value: p?.fraction ?? 0).tint(Color("TextPrimary"))
                            Text(p.map { $0.totalBytes > 0 ? "\(Int(($0.fraction * 100).rounded()))% · \(FwText.deviceSize(Double($0.receivedBytes))) of \(FwText.deviceSize(Double($0.totalBytes))) · background" : "Checking the signed manifest…" } ?? "Starting…")
                                .font(.system(size: 12).monospacedDigit()).foregroundColor(Color("TextSecondary"))
                        }
                    }
                    Spacer()
                    if downloads.errors[key] != nil {
                        Button("Dismiss") { downloads.clearError(key) }.buttonStyle(.borderless)
                    } else {
                        Button("Cancel") { downloads.cancel(modelId: parts.first ?? "", quant: parts.last ?? "") }.buttonStyle(.borderless)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var downloadedSection: some View {
        Section {
            if rt.installs.isEmpty {
                FriendlyStateView(
                    title: "No models on this iPhone yet",
                    message: "Pick one that fits in the catalog. It downloads in the background and then runs here, even offline.",
                    actionTitle: "Browse models that fit", action: onBrowse,
                    art: .model, size: .panel)
            } else {
                ForEach(rt.installs) { i in
                    HStack(spacing: 10) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(short(i.modelId)).font(.system(size: 15)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                            Text("\(i.quant) · \(i.engine == .mlx ? "MLX" : "llama.cpp") · \(FwText.deviceSize(Double(i.sizeBytes)))\(i.verified ? " · checked" : "")")
                                .font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                        }
                        Spacer()
                        Button("Remove") { confirmRemove = i }
                            .font(.system(size: 15))
                            .foregroundColor(Theme.statusError)
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Remove \(short(i.modelId))")
                        Button("Run") { onRun(OnDeviceModelId.make(i)) }
                            .font(.system(size: 15, weight: .semibold))
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Run \(short(i.modelId)) in chat")
                    }
                }
            }
        } header: {
            Text("On this iPhone")
        } footer: {
            Text("Models stay on this iPhone and are not backed up to iCloud. \(FwText.deviceSize(Double(rt.storageBytes))) used, \(FwText.deviceSize(Double(rt.freeDiskBytes))) free.")
        }
    }
}
