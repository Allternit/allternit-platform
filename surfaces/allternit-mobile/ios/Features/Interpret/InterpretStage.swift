import LiveKit
import AVKit
import PDFKit
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Interpretation opens from the voice controls. The stage fades in quietly;
/// Home has no interpretation card or traveling hero.
struct InterpretStage: View {
  @ObservedObject var store: InterpretStore
  @ObservedObject private var audio: InterpretAudio
  private let scope: UUID
  @Environment(\.scenePhase) private var scenePhase
  @State private var photo: PhotosPickerItem?
  @State private var showPhotos = false
  @State private var showCamera = false
  @State private var showFiles = false
  @State private var showTextSource = false
  @State private var selectedText = ""
  @State private var showSource = false
  @State private var question = ""
  @State private var slow = false
  @State private var showPeople = false
  @State private var confirmRemoval = false
  @State private var approvesBoth = false
  @State private var otherLanguage: InterpretLanguage = .en
  @State private var pickerTask: Task<Void, Never>?
  @State private var importError: String?
  init(store: InterpretStore) {
    self.store = store
    self.audio = store.audio
    self.scope = store.accountScope
  }
  private func t(_ key: InterpretText) -> String { key.text(store.language) }
  var body: some View {
    NavigationStack {
      VStack(spacing: 16) {
        ScrollView {
          VStack(spacing: 22) {
            InterpretMark().frame(width: 116, height: 116).padding(.top, 22)
            Text(t(.welcome)).font(.system(.title2, design: .serif)).multilineTextAlignment(.center)
            Picker(
              t(.otherLanguage),
              selection: Binding(get: { store.language }, set: { store.chooseLanguage($0) })
            ) {
              ForEach(InterpretLanguage.allCases) { language in Text(language.label).tag(language) }
            }.pickerStyle(.menu).disabled(
              store.busy || store.pendingRecovery || store.hasLiveConnection || audio.recording)
            if !store.signedIn { Button(t(.signIn)) { AuthManager.shared.isPresentingAuth = true } }
            if store.busy { ProgressView(t(.waiting)) }
            if let reason = store.pause { pausedCard(reason) }
            if let live = store.live { InterpretLiveStatus(live: live, language: store.language) }
            if store.failure != nil {
              Text(
                t(store.failure?.code == "device-capability-required" ? .permission : .unavailable)
              )
              .font(.subheadline).multilineTextAlignment(.center)
              Button(t(.retry)) { store.pendingRecovery ? store.recover() : store.refresh() }
                .disabled(store.busy)
            }
            if store.turns.last?.result?.uncertainty == "needs_better_source" { Text(t(.clearer)) }
            if store.sharedSource != nil {
              Button(t(.attach)) { store.attachSharedSource() }.disabled(
                !store.ready("vision") || store.busy)
            }
            sources
            if store.historyCursor != nil {
              Button(t(.earlier)) { store.loadEarlier() }.disabled(store.busy)
            }
            ForEach(store.turns) { turn in resultCard(turn) }
            if let session = store.session { InterpretHumanHelp(store: store, session: session) }
            details
          }.padding(.horizontal, 24).padding(.bottom, 12)
        }
        ViewThatFits(in: .horizontal) {
          HStack(spacing: 24) { primaryControls }
          VStack(spacing: 16) { primaryControls }
        }.font(.body).buttonStyle(.plain).padding(.horizontal, 18)
        HStack(alignment: .bottom) {
          TextField(t(.question), text: $question, axis: .vertical).lineLimit(1...4).textFieldStyle(
            .roundedBorder)
          Button {
            store.submit(question)
            question = ""
          } label: {
            Image(systemName: "arrow.up.circle.fill").font(.title)
          }
          .disabled(
            !store.canAsk || question.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
          )
          .accessibilityLabel(t(.question))
        }.padding(.horizontal, 20).padding(.bottom, 12)
      }
      .background(Color("BgPrimary").ignoresSafeArea()).foregroundStyle(Color("TextPrimary"))
      .navigationTitle(SpeechCatalog.name).navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button(t(.close)) {
            pickerTask?.cancel()
            store.close()
          }
        }
        ToolbarItem(placement: .primaryAction) {
          Button {
            showPeople = true
          } label: {
            Image(systemName: "person.2")
          }.accessibilityLabel(t(.twoPeople))
        }
      }
      .environment(\.layoutDirection, store.language == .ar ? .rightToLeft : .leftToRight)
      .photosPicker(
        isPresented: $showPhotos, selection: $photo, matching: .any(of: [.images, .videos])
      )
      .fileImporter(
        isPresented: $showFiles,
        allowedContentTypes: [
          .jpeg, .png, .webP, .pdf, .plainText, .mpeg4Movie, UTType(filenameExtension: "webm") ?? .movie,
        ]
      ) { result in
        guard scope == store.accountScope else { return }
        do { store.attach(try result.get()) } catch { importError = error.localizedDescription }
      }
      .sheet(isPresented: $showCamera) {
        InterpretCamera { image in
          guard scope == store.accountScope else { return }
          showCamera = false
          do {
            guard let data = image.jpegData(compressionQuality: 0.95), data.count <= 104_857_600
            else { throw URLError(.dataLengthExceedsMaximum) }
            let url = try InterpretMedia.scratch().appendingPathComponent(
              UUID().uuidString + ".jpg")
            try data.write(to: url, options: [.atomic, .completeFileProtection])
            store.attach(url)
          } catch { importError = error.localizedDescription }
        } cancelled: {
          showCamera = false
        }
      }
      .sheet(isPresented: $showTextSource) {
        NavigationStack {
          TextEditor(text: $selectedText).padding().navigationTitle("Text to read or translate")
            .toolbar {
              ToolbarItem(placement: .cancellationAction) { Button(t(.cancel)) { selectedText = ""; showTextSource = false } }
              ToolbarItem(placement: .confirmationAction) { Button(t(.attach)) { store.attachText(selectedText); selectedText = ""; showTextSource = false }.disabled(selectedText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || selectedText.utf8.count > 8000) }
            }
        }
      }
      .sheet(isPresented: $showSource) {
        if let url = store.localSource { InterpretSourcePreview(url: url, title: t(.original)) }
      }
      .sheet(isPresented: $showPeople) { people }
      .confirmationDialog(t(.close), isPresented: $confirmRemoval, titleVisibility: .visible) {
        Button(
          store.activeTrack == "a"
            ? "Delete this conversation and its derived media" : "Leave this conversation",
          role: .destructive
        ) { store.deleteOrLeave() }
        Button(t(.cancel), role: .cancel) {}
      }
      .onChange(of: photo) { _, item in pick(item) }
      .onChange(of: scenePhase) { _, phase in
        if phase != .active {
          pickerTask?.cancel()
          store.suspend()
        }
      }
      .onDisappear {
        pickerTask?.cancel()
        store.suspend()
      }
      .alert(
        t(.unavailable),
        isPresented: Binding(get: { importError != nil }, set: { if !$0 { importError = nil } })
      ) {
        Button(t(.done), role: .cancel) { importError = nil }
      } message: {
        Text(t(.permission))
      }
    }
  }
  @ViewBuilder private var primaryControls: some View {
    Menu {
      Button(t(.camera), systemImage: "camera") {
        pickerTask = Task {
          let allowed = await AVCaptureDevice.requestAccess(for: .video)
          guard !Task.isCancelled, scope == store.accountScope else { return }
          if allowed && UIImagePickerController.isSourceTypeAvailable(.camera) {
            showCamera = true
          } else {
            importError = t(.permission)
          }
        }
      }
      Button(t(.photos), systemImage: "photo.on.rectangle") { showPhotos = true }
    } label: {
      Label(t(.show), systemImage: "camera")
    }
    .disabled(
      !store.ready("vision") || store.activeTrack != "a" || store.busy || store.pendingRecovery)
    Button {
      store.talk()
    } label: {
      Label(
        t(store.live?.listening == true ? .stop : .talk),
        systemImage: store.live?.listening == true ? "stop.circle.fill" : "mic.fill"
      )
      .padding(16).background(Color("BgTertiary"), in: Capsule())
    }.disabled(store.live?.listening != true && !store.canTalk)
    Menu {
      Button(t(.share), systemImage: "doc") { showFiles = true }
      Button("Paste text", systemImage: "text.alignleft") { showTextSource = true }
    } label: {
      Label(t(.share), systemImage: "square.and.arrow.up")
    }
    .disabled(
      !store.ready("vision") || store.activeTrack != "a" || store.busy || store.pendingRecovery)
    if audio.playing || store.hasLiveConnection {
      Button {
        store.stopOutput()
      } label: {
        Image(systemName: "pause.circle").font(.title2)
      }.accessibilityLabel(t(.stop))
    }
  }
  @ViewBuilder private var sources: some View {
    if !store.contexts.isEmpty || store.localSource != nil {
      VStack(alignment: .leading, spacing: 12) {
        Text(t(.retained)).font(.subheadline)
        Button(t(.original)) { showSource = true }.disabled(store.localSource == nil)
        ForEach(store.contexts) { context in
          Button(t(.original)) { store.viewSource(context) }.disabled(store.busy)
        }
        HStack {
          Button(t(.read)) { store.submit(operation: "read") }
          Button(t(.explain)) { store.submit(operation: "explain") }
        }.buttonStyle(.bordered).disabled(!store.canAsk || store.contexts.isEmpty)
      }.padding(16).background(Color("BgTertiary"), in: RoundedRectangle(cornerRadius: 18))
    }
  }
  private func resultCard(_ turn: InterpretTurn) -> some View {
    VStack(alignment: .leading, spacing: 12) {
      if let result = turn.result {
        let heading: InterpretText =
          result.resolvedOperation == "read"
          ? .read : result.resolvedOperation == "explain" ? .explain : .answer
        HStack {
          Text(t(heading)).font(.headline)
          if store.session?.mode == "two_person" {
            Image(
              systemName: turn.track == store.activeTrack ? "arrow.up.right" : "arrow.down.left")
          }
          Text(result.language.label).font(.caption)
        }
        DisclosureGroup(t(.source)) {
          Text(result.sourceText).textSelection(.enabled).frame(
            maxWidth: .infinity, alignment: .leading)
        }
        Text(result.text).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
          .environment(\.layoutDirection, result.language == .ar ? .rightToLeft : .leftToRight)
        if let corrections = turn.corrections {
          ForEach(corrections) { correction in
            VStack(alignment: .leading, spacing: 8) {
              Text("Human correction").font(.caption)
              Text(correction.text).textSelection(.enabled)
              if !correction.note.isEmpty { Text(correction.note).font(.caption) }
            }.padding().background(Color("BgPrimary"), in: RoundedRectangle(cornerRadius: 12))
          }
        }
        if result.uncertainty != "none_reported" {
          Label(t(.clearer), systemImage: "exclamationmark.triangle").font(.caption)
        }
        if result.speech.state == "ready", store.canPlay(turn) {
          HStack {
            Button(t(.listen)) { store.listen(turn, slow: slow) }
            Toggle(t(.slower), isOn: $slow).toggleStyle(.switch)
          }
        }
      } else {
        Text(t(turn.terminal ? .paused : .waiting))
      }
    }.padding(16).background(Color("BgTertiary"), in: RoundedRectangle(cornerRadius: 18))
  }
  private func pausedCard(_ reason: InterpretPauseReason) -> some View {
    VStack(spacing: 12) {
      Image(systemName: reason.icon).font(.system(size: 34)).accessibilityHidden(true)
      Text(reason.title).font(.headline)
      if !audio.routeLabel.isEmpty {
        Text(audio.routeLabel).font(.footnote).foregroundStyle(.secondary)
      }
      Button {
        store.resume()
      } label: {
        Label("Resume", systemImage: "play.fill").font(.title3.weight(.semibold))
          .frame(maxWidth: .infinity).padding(.vertical, 16)
          .background(Color("BgTertiary"), in: Capsule())
      }
    }
    .padding(20).frame(maxWidth: .infinity)
    .background(Color("BgTertiary"), in: RoundedRectangle(cornerRadius: 18))
    .accessibilityElement(children: .contain)
  }
  private var details: some View {
    DisclosureGroup(t(.details)) {
      VStack(alignment: .leading, spacing: 12) {
        if let notice = store.notice { Text(notice) }
        if let error = store.failure {
          Text(error.message)
          Text(error.code).font(.caption)
          if !error.requestId.isEmpty {
            Text("Request \(error.requestId)").font(.caption2).textSelection(.enabled)
          }
          if let delay = error.retryAfterMs { Text("Retry after \(max(1, delay / 1000)) seconds") }
        }
        Text(
          "Live PCM: source STT readiness. Partial captions: liveStt readiness. Physical duplex and latency remain unverified."
        )
        Text(
          "Input: \(store.ready("stt") ? "ready" : "unavailable") · Output: \(store.ready("tts") ? "ready" : "unavailable")"
        )
        if let caps = store.capabilities {
          Text(
            "Remaining turns: \(caps.usage.remainingTurns) · Period ends: \(caps.usage.periodEndsAt)"
          )
        }
        ForEach(store.contexts) { context in
          Text("\(context.coverage) · \(context.state) · expires \(context.expiresAt)")
        }
        ForEach(store.turns) { turn in
          Text("\(turn.track) · \(turn.status) · settlement \(turn.settlement)")
          if let result = turn.result {
            Text("Speech: \(result.speech.state) · \(result.speech.reason ?? "")")
            ForEach(Array(result.evidence.enumerated()), id: \.offset) { _, evidence in
              Text(
                "\(evidence.contextId) · frame \(evidence.frameAtMs.map(String.init) ?? "—") ms · audio \(evidence.startMs.map(String.init) ?? "—")–\(evidence.endMs.map(String.init) ?? "—") ms\n\(evidence.quote ?? "")"
              )
            }
          }
        }
        Button(t(.retry)) { store.refresh() }.disabled(store.busy)
        if store.failure?.code == "track-in-use" {
          Button("Take over my track on this device") { store.takeOverLiveTrack() }
        }
        if store.pendingRecovery { Button(t(.reconnect)) { store.recover() }.disabled(store.busy) }
        Button(t(audio.recording ? .finish : .recorded)) { store.recordedTalk() }.disabled(
          !audio.recording && !store.canTalk)
        if audio.recording { Text("WAV · one phrase · 30 seconds maximum") }
        if store.canRetryRecording { Button(t(.retry)) { store.retryRecording() } }
        if store.session != nil {
          Button(
            store.activeTrack == "a" ? "Delete conversation" : "Leave conversation",
            role: .destructive
          ) { confirmRemoval = true }
        }
        Button(t(.cancel)) {
          store.cancelInput()
          store.stopLive()
        }
      }.font(.caption).frame(maxWidth: .infinity, alignment: .leading).padding(.top, 10)
    }
  }
  private var people: some View {
    NavigationStack {
      Form {
        Picker(t(.otherLanguage), selection: $otherLanguage) {
          ForEach(InterpretLanguage.allCases) { language in Text(language.label).tag(language) }
        }
        Toggle(t(.payBoth), isOn: $approvesBoth)
        Button(t(.invite)) { store.createInvitation(otherLanguage: otherLanguage) }
          .disabled(!approvesBoth || store.busy || store.capabilities?.twoPerson.ready != true)
        if let invitation = store.invitation, let url = invitationURL(invitation) {
          ShareLink(item: url) { Label(t(.share), systemImage: "square.and.arrow.up") }
          Text(invitation.expiresAt).font(.caption)
        }
        Text(
          "Two signed-in devices with headsets. Same-device duplex is unverified. The invited person can access this session's attached sources."
        ).font(.caption)
        if let failure = store.failure { Text(failure.message).font(.caption) }
      }.navigationTitle(t(.twoPeople)).toolbar { Button(t(.done)) { showPeople = false } }
    }
  }
  private func invitationURL(_ invitation: InterpretInvitation) -> URL? {
    var parts = URLComponents()
    parts.scheme = "allternit"
    parts.host = "interpret"
    parts.path = "/join"
    parts.queryItems = [
      .init(name: "inviteId", value: invitation.inviteId),
      .init(name: "secret", value: invitation.secret),
    ]
    return parts.url
  }
  private func pick(_ item: PhotosPickerItem?) {
    pickerTask?.cancel()
    pickerTask = Task {
      do {
        guard let item else { return }
        if item.supportedContentTypes.contains(where: { $0.conforms(to: .movie) }) {
          guard let movie = try await item.loadTransferable(type: InterpretPickedMovie.self) else {
            return
          }
          try Task.checkCancellation()
          guard scope == store.accountScope else { return }
          store.attach(movie.url)
        } else {
          guard let image = try await item.loadTransferable(type: InterpretPickedImage.self) else {
            return
          }
          try Task.checkCancellation()
          guard scope == store.accountScope else { return }
          store.attach(image.url)
        }
      } catch is CancellationError {} catch { importError = error.localizedDescription }
      photo = nil
    }
  }
}
private struct InterpretLiveStatus: View {
  @ObservedObject var live: InterpretLiveTrack
  let language: InterpretLanguage
  var body: some View {
    VStack(spacing: 6) {
      Label(
        (live.listening ? InterpretText.listening : .paused).text(language),
        systemImage: live.listening ? "waveform" : "pause.circle")
      if !live.partial.isEmpty { Text(live.partial).font(.subheadline) }
    }.accessibilityAddTraits(.updatesFrequently)
  }
}
struct InterpretMark: View {
  var body: some View {
    GeometryReader { geo in
      ZStack {
        Circle().fill(Color("BgTertiary")).padding(geo.size.width * 0.06)
        Circle().stroke(Color("BorderSubtle"), lineWidth: 1)
        Image("MatrixLogo").resizable().renderingMode(.template).scaledToFit()
          .foregroundStyle(Color("TextPrimary")).padding(geo.size.width * 0.27)
      }
    }.accessibilityHidden(true)
  }
}
private struct InterpretSourcePreview: View {
  let url: URL
  let title: String
  @State private var player: AVPlayer?
  @Environment(\.scenePhase) private var phase
  var body: some View {
    NavigationStack {
      Group {
        if ["mp4", "webm", "mov"].contains(url.pathExtension.lowercased()) {
          VideoPlayer(player: player).onAppear { player = AVPlayer(url: url) }.onDisappear {
            player?.pause()
            player = nil
          }
        } else if url.pathExtension.lowercased() == "pdf" {
          InterpretPDFPreview(url: url)
        } else if url.pathExtension.lowercased() == "txt" {
          ScrollView { Text((try? String(contentsOf: url, encoding: .utf8)) ?? "").textSelection(.enabled).padding() }
        } else if let image = UIImage(contentsOfFile: url.path) {
          InterpretZoomImage(image: image, label: title)
        } else {
          Text(title)
        }
      }.navigationTitle(title).navigationBarTitleDisplayMode(.inline)
        .onChange(of: phase) { _, phase in if phase != .active { player?.pause() } }
    }
  }
}
private struct InterpretCamera: UIViewControllerRepresentable {
  let picked: (UIImage) -> Void
  let cancelled: () -> Void
  func makeCoordinator() -> Coordinator { Coordinator(self) }
  func makeUIViewController(context: Context) -> UIImagePickerController {
    let picker = UIImagePickerController()
    picker.sourceType = .camera
    picker.delegate = context.coordinator
    picker.mediaTypes = [UTType.image.identifier]
    return picker
  }
  func updateUIViewController(_ uiViewController: UIImagePickerController, context: Context) {}
  final class Coordinator: NSObject, UINavigationControllerDelegate, UIImagePickerControllerDelegate
  {
    let parent: InterpretCamera
    init(_ parent: InterpretCamera) { self.parent = parent }
    func imagePickerControllerDidCancel(_ picker: UIImagePickerController) { parent.cancelled() }
    func imagePickerController(
      _ picker: UIImagePickerController,
      didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
    ) {
      if let image = info[.originalImage] as? UIImage {
        parent.picked(image)
      } else {
        parent.cancelled()
      }
    }
  }
}
struct InterpretPresentation: ViewModifier {
  @ObservedObject private var store = InterpretStore.shared
  @ObservedObject private var auth = AuthManager.shared
  @Environment(\.scenePhase) private var phase
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  func body(content: Content) -> some View {
    ZStack {
      content.allowsHitTesting(!store.presented).accessibilityHidden(store.presented)
      if store.presented {
        InterpretStage(store: store).id(store.accountScope).zIndex(1)
          .transition(reduceMotion ? .opacity : .opacity.combined(with: .offset(y: 10)))
      }
    }
    .animation(
      reduceMotion ? .easeOut(duration: 0.1) : .spring(response: 0.38, dampingFraction: 0.90),
      value: store.presented
    )
    .onAppear {
      store.bindAccount()
      store.importShared()
    }
    .onChange(of: auth.isSignedIn) { _, signedIn in
      store.bindAccount()
      if signedIn && store.presented { store.open() }
    }
    .onChange(of: phase) { _, phase in
      if phase == .active {
        store.bindAccount()
        store.importShared()
      } else {
        store.suspend()
      }
    }
  }
}
enum InterpretEntry {
  @MainActor static func handle(_ url: URL) -> Bool {
    let isCustom = url.scheme == "allternit" && url.host == "interpret"
    let isUniversal =
      url.scheme == "https" && ["ai.allternit.com", "m.allternit.com"].contains(url.host ?? "")
      && url.pathComponents.dropFirst().first == "interpret"
    guard isCustom || isUniversal else { return false }
    let parts = Array(url.pathComponents.dropFirst())
    let id = isCustom ? parts.first : parts.dropFirst().first
    if id == "join",
      let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems,
      let inviteID = query.first(where: { $0.name == "inviteId" })?.value,
      UUID(uuidString: inviteID) != nil,
      let secret = query.first(where: { $0.name == "secret" })?.value, !secret.isEmpty,
      secret.utf8.count <= 512
    {
      InterpretStore.shared.openJoin(
        .init(inviteId: inviteID, secret: secret, expiresAt: "", track: "b"))
      return true
    }
    guard id == nil || UUID(uuidString: id ?? "") != nil else { return true }
    InterpretStore.shared.open(sessionID: id)
    return true
  }
}

private struct InterpretZoomImage: UIViewRepresentable {
  let image: UIImage
  let label: String
  func makeCoordinator() -> Coordinator { Coordinator() }
  func makeUIView(context: Context) -> InterpretZoomScroll {
    let view = InterpretZoomScroll()
    view.imageView.image = image
    view.imageView.frame = CGRect(origin: .zero, size: image.size)
    view.imageView.isAccessibilityElement = true
    view.imageView.accessibilityLabel = label
    view.contentSize = image.size
    view.delegate = context.coordinator
    return view
  }
  func updateUIView(_ view: InterpretZoomScroll, context: Context) {}
  final class Coordinator: NSObject, UIScrollViewDelegate {
    func viewForZooming(in scrollView: UIScrollView) -> UIView? {
      (scrollView as? InterpretZoomScroll)?.imageView
    }
    func scrollViewDidZoom(_ scrollView: UIScrollView) {
      (scrollView as? InterpretZoomScroll)?.centerImage()
    }
  }
}
private final class InterpretZoomScroll: UIScrollView {
  let imageView = UIImageView()
  private var fittedBounds = CGSize.zero
  override init(frame: CGRect) {
    super.init(frame: frame)
    addSubview(imageView)
    contentInsetAdjustmentBehavior = .never
    bouncesZoom = true
  }
  required init?(coder: NSCoder) { return nil }
  override func layoutSubviews() {
    super.layoutSubviews()
    if bounds.size != fittedBounds, bounds.width > 0, bounds.height > 0,
      let size = imageView.image?.size, size.width > 0, size.height > 0
    {
      fittedBounds = bounds.size
      let fit = min(bounds.width / size.width, bounds.height / size.height)
      minimumZoomScale = fit
      maximumZoomScale = max(1, fit * 8)
      zoomScale = fit
      centerImage()
    }
  }
  func centerImage() {
    contentInset = UIEdgeInsets(
      top: max(0, (bounds.height - contentSize.height) / 2),
      left: max(0, (bounds.width - contentSize.width) / 2), bottom: 0, right: 0)
  }
}

private struct InterpretPDFPreview: UIViewRepresentable {
  let url: URL
  func makeUIView(context: Context) -> PDFView {
    let view = PDFView()
    view.autoScales = true
    view.displayMode = .singlePageContinuous
    view.document = PDFDocument(url: url)
    return view
  }
  func updateUIView(_ view: PDFView, context: Context) {}
}


private struct InterpretAgencySummary: Decodable, Identifiable {
  let orgId: String; let displayName: String
  var id: String { orgId }
}
private struct InterpretReviewRequest: Decodable, Identifiable {
  let id: String; let state: String; let assignedUserId: String?
}
private struct InterpretRoomGrant: Decodable { let url: String; let token: String }

@MainActor
private final class InterpretHumanModel: ObservableObject {
  @Published var agencies: [InterpretAgencySummary] = []
  @Published var request: InterpretReviewRequest?
  @Published var room: LiveKit.Room?
  @Published var busy = false
  @Published var error: String?
  private let client: InterpretClient
  private var keys: [String: String] = [:]
  private var generation = UUID()
  init(owner: String) { self.client = InterpretClient(owner: owner) }
  func load(_ sid: String) async {
    guard !busy else { return }
    let pin = generation
    do {
      let agencies: InterpretPage<InterpretAgencySummary> = try await client.call("interpret/agencies")
      let requests: InterpretPage<InterpretReviewRequest> = try await client.call("interpret/sessions/\(sid)/reviews")
      guard generation == pin, !Task.isCancelled else { return }
      self.agencies = agencies.items
      request = requests.items.first { ["queued", "assigned", "human"].contains($0.state) }
      error = nil
    } catch is CancellationError {} catch { if generation == pin { self.error = error.localizedDescription } }
  }
  func post<T: Decodable, B: Encodable>(_ path: String, _ body: B) async throws -> T {
    let encoder = JSONEncoder(); encoder.outputFormatting = .sortedKeys
    let data = try encoder.encode(body)
    let signature = path + String(decoding: data, as: UTF8.self)
    let key = keys[signature] ?? UUID().uuidString
    guard keys.count < 20 || keys[signature] != nil else { throw InterpretFailure.local("operation-in-progress", "Recover the earlier interpreter request first.") }
    keys[signature] = key
    let value: T = try await client.call(path, method: "POST", body: data, key: key)
    keys.removeValue(forKey: signature)
    return value
  }
  func ask(_ sid: String, agency: String, share: Bool) async {
    struct Input: Encodable { let orgId: String; let shareSources: Bool; let reason = "" }
    guard !busy else { return }; busy = true; defer { busy = false }
    let pin = generation
    do {
      let value: InterpretReviewRequest = try await post("interpret/sessions/\(sid)/reviews", Input(orgId: agency, shareSources: share))
      guard generation == pin, !Task.isCancelled else { return }; request = value; error = nil
    } catch { if generation == pin { self.error = error.localizedDescription } }
  }
  func connect(_ sid: String) async {
    struct Input: Encodable { let requestId: String; let consentToAudio = true }
    guard let request, request.assignedUserId != nil, !busy else { return }
    busy = true; defer { busy = false }; let pin = generation
    do {
      let grant: InterpretRoomGrant = try await post("interpret/sessions/\(sid)/human-room", Input(requestId: request.id))
      guard generation == pin, !Task.isCancelled else { return }
      let next = LiveKit.Room(); room = next
      try await next.connect(url: grant.url, token: grant.token)
      guard generation == pin, room === next, !Task.isCancelled else { await next.disconnect(); return }
      try await next.localParticipant.setMicrophone(enabled: true)
      error = nil
    } catch { leave(); if generation == pin { self.error = error.localizedDescription } }
  }
  func cancel(_ sid: String) async {
    struct Empty: Encodable {}
    guard let request, !busy else { return }; busy = true; defer { busy = false }
    do {
      let _: InterpretReviewRequest = try await post("interpret/sessions/\(sid)/reviews/\(request.id)/cancel", Empty())
      leave(); self.request = nil; error = nil
    } catch { self.error = error.localizedDescription }
  }
  func leave() { let old = room; room = nil; Task { await old?.disconnect() } }
  func close() { generation = UUID(); leave() }
}

private struct InterpretHumanHelp: View {
  @ObservedObject var store: InterpretStore
  let session: InterpretSession
  @StateObject private var model: InterpretHumanModel
  @State private var agency = ""
  @State private var share = false
  @State private var expanded = false
  @Environment(\.scenePhase) private var phase
  init(store: InterpretStore, session: InterpretSession) {
    self.store = store; self.session = session
    _model = StateObject(wrappedValue: InterpretHumanModel(owner: AuthManager.shared.currentUserId ?? ""))
  }
  private func h(_ key: InterpretHumanText) -> String { key.text(store.language) }
  var body: some View {
    DisclosureGroup(h(.title), isExpanded: $expanded) {
      VStack(alignment: .leading, spacing: 12) {
        if let request = model.request {
          Text(h(request.state == "queued" ? .waiting : .join))
          if request.assignedUserId != nil, model.room == nil {
            Button(h(.join)) { store.suspend(); Task { await model.connect(session.id); store.refresh() } }
          }
          if let room = model.room { InterpretHumanRoomStatus(room: room); Button(h(.leave)) { model.leave() } }
          Button(h(.cancel)) { Task { await model.cancel(session.id); store.refresh() } }
        } else {
          if model.agencies.isEmpty && session.agencyId == nil { Text(h(.none)) }
          Picker(h(.agency), selection: $agency) {
            Text(h(.agency)).tag("")
            ForEach(model.agencies) { Text($0.displayName).tag($0.orgId) }
            if let id = session.agencyId, !model.agencies.contains(where: { $0.orgId == id }) { Text("Your agency").tag(id) }
          }
          Toggle(h(.share), isOn: $share)
          Button(h(.request)) { Task { await model.ask(session.id, agency: agency, share: share); store.refresh() } }.disabled(agency.isEmpty)
        }
        if let error = model.error { Text(error).font(.caption); Button("Refresh") { Task { await model.load(session.id) } } }
        Link("Agency staff desk", destination: URL(string: "https://ai.allternit.com/interpret/desk")!)
      }.disabled(model.busy).padding(.top, 10)
    }
    .task(id: "\(session.id):\(expanded)") {
      guard expanded || session.assistance?.requestId != nil else { return }
      while !Task.isCancelled {
        await model.load(session.id)
        do { try await Task.sleep(for: .seconds(4)) } catch { return }
      }
    }
    .onChange(of: phase) { _, next in if next != .active { model.leave() } }
    .onChange(of: session.assistance?.state) { _, state in if !["human", "ending"].contains(state ?? "") { model.leave() } }
    .onDisappear { model.close() }
  }
}
private struct InterpretHumanRoomStatus: View {
  @ObservedObject var room: LiveKit.Room
  var body: some View { Text(room.connectionState == .connected ? "Interpreter audio connected" : "Interpreter audio connecting or disconnected").font(.subheadline) }
}
