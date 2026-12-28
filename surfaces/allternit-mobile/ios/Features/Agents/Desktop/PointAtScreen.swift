import SwiftUI
import UIKit

// -----------------------------------------------------------------------------
// Point and ask on a bot's computer (Android PointAtScreen.kt, web
// MarkOverlay.tsx): freeze the picture, box a part of it or take the whole
// screen, and send it with a question. The picture stays on the phone until
// Send.
// -----------------------------------------------------------------------------

/// The part of the screen the person marked: `box` in the pixels of a `screen`-sized picture.
struct ScreenMark {
    let image: CGImage
    let box: CGRect
    let screen: CGSize
    let whole: Bool

    /// The question as sent: for a part, it says where on the screen the picture was.
    func question(_ text: String) -> String {
        whole ? text : "\(text)\n\n\(Self.place(box, screen))"
    }

    static func place(_ box: CGRect, _ screen: CGSize) -> String {
        "(The picture is part of your screen: left \(Int(box.minX)), top \(Int(box.minY)), \(Int(box.width)) by \(Int(box.height)), on a \(Int(screen.width)) by \(Int(screen.height)) screen.)"
    }
}

enum PointAtScreen {
    /// Where a picture is drawn when it fits whole inside `frame`.
    static func containRect(_ frame: CGSize, picture: CGSize) -> CGRect {
        guard picture.width > 0, picture.height > 0, frame.width > 0, frame.height > 0 else { return .zero }
        let scale = min(frame.width / picture.width, frame.height / picture.height)
        let w = picture.width * scale, h = picture.height * scale
        return CGRect(x: (frame.width - w) / 2, y: (frame.height - h) / 2, width: w, height: h)
    }

    /// A drag from `a` to `b` in the picture's own pixels; nil when it is shorter than `minSize` either way (a stray tap).
    static func boxOnPicture(_ a: CGPoint, _ b: CGPoint, shown: CGRect, picture: CGSize, minSize: CGFloat) -> CGRect? {
        let w = abs(a.x - b.x), h = abs(a.y - b.y)
        guard shown.width > 0, w >= minSize, h >= minSize else { return nil }
        let scale = picture.width / shown.width
        let left = min(max(((min(a.x, b.x) - shown.minX) * scale).rounded(), 0), picture.width - 1)
        let top = min(max(((min(a.y, b.y) - shown.minY) * scale).rounded(), 0), picture.height - 1)
        let width = min(max((w * scale).rounded(), 1), picture.width - left)
        let height = min(max((h * scale).rounded(), 1), picture.height - top)
        return CGRect(x: left, y: top, width: width, height: height)
    }

    struct SendError: LocalizedError {
        let errorDescription: String?
    }

    /// Sends a marked picture and its question into the bot's work: what it is
    /// doing now, else its main chat. Returns the chat it went to; a throw
    /// means it must not be shown as sent. Nothing here resends.
    @MainActor
    static func send(bot: AgentRecord, text: String, mark: ScreenMark) async throws -> String {
        guard let png = UIImage(cgImage: mark.image).pngData() else {
            throw SendError(errorDescription: "Couldn't read the picture. Try again.")
        }
        let name = mark.whole ? "screen.png" : "part-of-screen.png"
        let url: String
        do {
            url = try await AgentChatClient().upload(name: name, mediaType: "image/png",
                                                     dataBase64: png.base64EncodedString()).url
        } catch {
            throw BotAttachmentUpload.Failure.uploadFailed(name)
        }
        let ref = AttachmentRef(url: url, dataBase64: nil, mediaType: "image/png", name: name)

        let store = BotModeStore.shared
        let threads = (try? await ThreadsClient.shared.listThreads(botId: bot.id)) ?? store.threads(for: bot.id)
        let working = threads
            .filter { $0.group == "working" && $0.currentSessionId?.isEmpty == false }
            .max { $0.lastActivityAt < $1.lastActivityAt }?.currentSessionId
        let sessionId: String
        if let working {
            sessionId = working
        } else {
            do {
                sessionId = try await store.mainChatSessionId(for: bot)
            } catch {
                throw SendError(errorDescription: "Couldn't send it. \(FriendlyErrorMessage.from(error))")
            }
        }

        // The call can answer only when the whole run ends, so only a quick
        // refusal counts as a failure (web steerMessage). The task isn't tied
        // to the viewer: closing it must not drop the question.
        let question = mark.question(text.trimmingCharacters(in: .whitespacesAndNewlines))
        let call = Task {
            try await BotModeClient.shared.sendUserMessage(sessionId: sessionId, text: question,
                                                           attachments: [ref], source: "steer")
        }
        let (answers, answer) = AsyncStream.makeStream(of: Result<Void, Error>?.self)
        Task { answer.yield(await call.result) }
        Task {
            try? await Task.sleep(for: .seconds(5))
            answer.yield(nil)
        }
        for await early in answers {
            if case .failure(let error)? = early {
                // A dropped connection can lose the answer after the message arrived.
                throw SendError(errorDescription: error is URLError
                    ? "Couldn't confirm it was sent. Check the chat before sending again."
                    : "Couldn't send it. \(FriendlyErrorMessage.from(error))")
            }
            break
        }
        return sessionId
    }
}

/// The web's mark colour (MarkOverlay.tsx).
private let markColor = Color(red: 0xD9 / 255, green: 0x67 / 255, blue: 0x2B / 255)
private let pillInk = Color(red: 0x1F / 255, green: 0x1E / 255, blue: 0x1D / 255)

/// The frozen picture over the live screen. Lifting the finger takes the box;
/// "Whole screen" is the way without dragging.
struct MarkOverlay: View {
    let picture: CGImage
    let onMark: (ScreenMark) -> Void
    let onError: () -> Void
    let onCancel: () -> Void

    @GestureState var drawn: CGRect? = nil

    private var pictureSize: CGSize { CGSize(width: picture.width, height: picture.height) }

    var body: some View {
        GeometryReader { geometry in
            let shown = PointAtScreen.containRect(geometry.size, picture: pictureSize)
            ZStack(alignment: .topLeading) {
                Color.black
                Image(decorative: picture, scale: 1)
                    .resizable()
                    .overlay(Color.black.opacity(0.12))
                    .frame(width: shown.width, height: shown.height)
                    .position(x: shown.midX, y: shown.midY)
                if let drawn {
                    RoundedRectangle(cornerRadius: 6)
                        .fill(markColor.opacity(0.12))
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(markColor, lineWidth: 2))
                        .frame(width: drawn.width, height: drawn.height)
                        .position(x: drawn.midX, y: drawn.midY)
                }
            }
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .updating($drawn) { value, state, _ in
                        let a = clamp(value.startLocation, shown), b = clamp(value.location, shown)
                        state = CGRect(x: min(a.x, b.x), y: min(a.y, b.y), width: abs(a.x - b.x), height: abs(a.y - b.y))
                    }
                    .onEnded { value in
                        guard let box = PointAtScreen.boxOnPicture(
                            clamp(value.startLocation, shown), clamp(value.location, shown),
                            shown: shown, picture: pictureSize, minSize: 20
                        ) else { return }
                        take(box)
                    }
            )
            .accessibilityElement()
            .accessibilityLabel("A still picture of the screen. Drag over what you want to ask about, or choose Whole screen.")
        }
        .overlay(alignment: .bottom) {
            VStack(spacing: 8) {
                Text("Drag over what you want to ask about")
                    .font(.footnote)
                    .foregroundColor(.white)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 6)
                    .background(pillInk, in: Capsule())
                HStack(spacing: 8) {
                    pill("Whole screen", id: "botPointWhole") { take(nil) }
                    pill("Cancel", id: "botPointCancel", action: onCancel)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 12)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("botPointOverlay")
    }

    private func clamp(_ p: CGPoint, _ rect: CGRect) -> CGPoint {
        CGPoint(x: min(max(p.x, rect.minX), rect.maxX), y: min(max(p.y, rect.minY), rect.maxY))
    }

    private func take(_ part: CGRect?) {
        let box = part ?? CGRect(origin: .zero, size: pictureSize)
        guard let cut = part == nil ? picture : picture.cropping(to: box) else { return onError() }
        onMark(ScreenMark(image: cut, box: box, screen: pictureSize, whole: part == nil))
    }

    private func pill(_ title: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.subheadline.weight(.medium))
                .foregroundColor(pillInk)
                .padding(.horizontal, 18)
                .frame(minHeight: 48)
                .background(Color.white, in: Capsule())
        }
        .accessibilityIdentifier(id)
    }
}

/// The bar under the live screen: what was marked, the question, Send.
struct PointAskBar: View {
    let botName: String
    let mark: ScreenMark
    @Binding var text: String
    let sending: Bool
    let error: String?
    let onRemove: () -> Void
    let onSend: () -> Void

    @FocusState var focused: Bool

    private var ready: Bool { !sending && !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                Image(decorative: mark.image, scale: 1)
                    .resizable()
                    .scaledToFill()
                    .frame(width: 56, height: 40)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color("BorderSubtle"), lineWidth: 1))
                    .accessibilityLabel("The part you marked")
                Text(mark.whole ? "Whole screen" : "Part of the screen")
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
                Spacer()
                Button(action: onRemove) {
                    Image(systemName: "xmark")
                        .foregroundColor(Color("TextSecondary"))
                        .frame(width: 44, height: 44)
                }
                .disabled(sending)
                .accessibilityLabel("Remove the picture")
                .accessibilityIdentifier("botPointRemove")
            }
            HStack(alignment: .bottom, spacing: 8) {
                TextField("Ask about this…", text: $text, axis: .vertical)
                    .lineLimit(1...5)
                    .foregroundColor(Color("TextPrimary"))
                    .focused($focused)
                    .disabled(sending)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 12)
                    .frame(minHeight: 48)
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 24))
                    .accessibilityLabel("Message \(botName) about this")
                    .accessibilityIdentifier("botPointText")
                Button(action: onSend) {
                    Group {
                        if sending {
                            ProgressView().tint(Color("OnAccent"))
                        } else {
                            Image(systemName: "arrow.up")
                                .foregroundColor(ready ? Color("OnAccent") : Color("TextTertiary"))
                        }
                    }
                    .frame(width: 48, height: 48)
                    .background(ready || sending ? Color("AccentPrimary") : Color("FillNeutral"), in: Circle())
                }
                .disabled(!ready)
                .accessibilityLabel(sending ? "Sending…" : "Send")
                .accessibilityIdentifier("botPointSend")
            }
            if let error {
                Text(error)
                    .font(.footnote)
                    .foregroundColor(Theme.statusError)
                    .accessibilityIdentifier("botPointError")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Color("BgPrimary"))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("botPointAsk")
        .task { focused = true }
    }
}

/// One line under the live screen after a send (with the way to the answer) or
/// when no picture could be taken.
struct PointNote: View {
    let text: String
    let onOpenChat: (() -> Void)?
    let onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 4) {
            Text(text)
                .font(.subheadline)
                .foregroundColor(Color("TextPrimary"))
                .frame(maxWidth: .infinity, alignment: .leading)
            if let onOpenChat {
                Button("Open chat", action: onOpenChat)
                    .font(.subheadline.weight(.medium))
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("botPointOpenChat")
            }
            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 44, height: 44)
            }
            .accessibilityLabel("Close")
            .accessibilityIdentifier("botPointNoteClose")
        }
        .padding(.leading, 16)
        .padding(.trailing, 4)
        .background(Color("BgPrimary"))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("botPointNote")
        .task { UIAccessibility.post(notification: .announcement, argument: text) }
    }
}
