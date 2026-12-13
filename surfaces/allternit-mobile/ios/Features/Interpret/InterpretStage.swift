import AVKit
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

private struct InterpretMarkAnchor: PreferenceKey {
  static var defaultValue: [String: Anchor<CGRect>] { [:] }
  static func reduce(
    value: inout [String: Anchor<CGRect>], nextValue: () -> [String: Anchor<CGRect>]
  ) {
    value.merge(nextValue(), uniquingKeysWith: { _, latest in latest })
  }
}
private struct InterpretMarkPlace: View {
  let name: String
  var body: some View {
    Color.clear.anchorPreference(key: InterpretMarkAnchor.self, value: .bounds) { [name: $0] }
      .accessibilityHidden(true)
  }
}
struct InterpretHomeCard: View {
  @ObservedObject private var store = InterpretStore.shared
  var body: some View {
    Button {
      store.open()
    } label: {
      HStack(spacing: 14) {
        InterpretMarkPlace(name: "home").frame(width: 46, height: 46)
        VStack(alignment: .leading, spacing: 4) {
          Text(InterpretText.title.text(store.language)).font(.headline)
          Text(InterpretText.welcome.text(store.language)).font(.subheadline).foregroundStyle(
            Color("TextSecondary"))
        }
        Spacer(minLength: 0)
        Image(systemName: "arrow.up.right")
      }
      .padding(18).background(Color("BgTertiary"), in: RoundedRectangle(cornerRadius: 22))
      .foregroundStyle(Color("TextPrimary"))
    }.buttonStyle(.plain)
  }
}

/// Both Home and stage emit anchors. InterpretPresentation draws exactly one
/// mark above them, with the approved spring path or a reduced-motion fade.
struct InterpretStage: View {
  @ObservedObject var store: InterpretStore
  @ObservedObject private var audio: InterpretAudio
  private let scope: UUID
  @Environment(\.scenePhase) private var scenePhase
  @State private var photo: PhotosPickerItem?
  @State private var showPhotos = false
  @State private var showCamera = false
  @State private var showFiles = false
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
            InterpretMarkPlace(name: "stage").frame(width: 116, height: 116).padding(.top, 22)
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
      .navigationTitle(t(.title)).navigationBarTitleDisplayMode(.inline)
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
          .jpeg, .png, .webP, .mpeg4Movie, UTType(filenameExtension: "webm") ?? .movie,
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
    Button {
      showFiles = true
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
    .overlayPreferenceValue(InterpretMarkAnchor.self) { anchors in
      GeometryReader { proxy in
        if let target = anchors[store.presented ? "stage" : "home"] {
          let rect = proxy[target]
          InterpretMark().frame(width: rect.width, height: rect.height).position(
            x: rect.midX, y: rect.midY
          )
          .animation(
            reduceMotion ? nil : .spring(response: 0.38, dampingFraction: 0.90),
            value: store.presented)
        }
      }.allowsHitTesting(false).accessibilityHidden(true)
    }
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
