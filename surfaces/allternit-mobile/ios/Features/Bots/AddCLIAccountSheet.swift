import SwiftUI
import UIKit

/// Add account: a second sign-in of a CLI (Claude Code, Codex, Kimi Code) on
/// the computer that runs it. The same steps and parts as the connect sheet
/// (`ConnectSheetView`): open the vendor's page, then a code there or here.
/// With `existing` it signs that signed-out account in again instead; closing
/// it early then leaves the account as it was.
struct AddCLIAccountSheet: View {
    let provider: String
    let toolName: String
    var existing: ProviderAccount? = nil
    /// The accounts changed: read them again.
    let onChanged: () -> Void
    /// 404: this server can't sign an account in again.
    var onUnsupported: () -> Void = {}

    /// Outlives the view, so a sign-in that starts after Cancel is undone.
    @MainActor private final class Closed { var value = false }
    private enum Phase: Equatable { case name, starting, vendor, done, failed(String) }

    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @FocusState private var nameFocused: Bool
    @State private var closed = Closed()
    @State private var label = ""
    @State private var phase: Phase = .name
    @State private var nameError: String?
    /// The account signing in.
    @State private var accountId: String?
    /// Set only for an account this sheet added: the one thing it may delete.
    @State private var createdId: String?
    /// Bumped per sign-in, so a second try on the same account polls again.
    @State private var attempt = 0
    @State private var login: CLIAccountLogin?
    @State private var opened = false
    @State private var copied = false
    @State private var submitting = false
    @State private var codeError: String?

    private var trimmed: String { label.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    Text(existing.map { "\(toolName) signs in to \($0.title) again on your computer, with \(toolName)'s own page. Allternit never sees your password." }
                         ?? "\(toolName) signs in to another account on your computer, with \(toolName)'s own page. Your current account stays signed in. Allternit never sees your password.")
                        .font(.subheadline)
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                    content
                }
                .padding(EdgeInsets(top: 8, leading: 16, bottom: 24, trailing: 16))
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle(existing == nil ? "Add account" : "Sign in")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(phase == .done ? "Done" : "Cancel") { dismiss() }
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .task { if existing != nil { start() } }
        .task(id: attempt) { await poll() }
        .onDisappear { discard() }
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        // Signing in again needs no name: it starts by itself.
        case .name where existing != nil:
            starting
        case .name:
            VStack(alignment: .leading, spacing: 8) {
                TextField("Account name, for example Work", text: $label)
                    .font(.body)
                    .focused($nameFocused)
                    .submitLabel(.continue)
                    .onSubmit { start() }
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .accessibilityLabel("Account name")
                if let nameError {
                    Text(nameError).font(.footnote).foregroundColor(Theme.statusError)
                }
                Button("Continue") { start() }
                    .buttonStyle(ConnPrimaryButtonStyle(fill: true))
                    .frame(minHeight: 44)
                    .disabled(trimmed.isEmpty)
            }
            .onAppear { nameFocused = true }
        case .starting:
            starting
        case .vendor:
            vendorStep
        case .done:
            Label(existing.map { "\($0.title) is signed in" } ?? "\(trimmed) is added", systemImage: "checkmark.circle.fill")
                .font(.subheadline.weight(.medium))
                .foregroundColor(Theme.statusSuccess)
            Text("Choose it in the account list to use it in this thread.")
                .font(.footnote)
                .foregroundColor(Color("TextSecondary"))
        case .failed(let message):
            VStack(alignment: .leading, spacing: 8) {
                Text(message)
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                    .fixedSize(horizontal: false, vertical: true)
                Button("Try again") {
                    phase = .name
                    if existing != nil { start() }
                }
                    .buttonStyle(ConnPrimaryButtonStyle())
                    .frame(minHeight: 44)
            }
        }
    }

    private var starting: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text("Getting your sign-in ready…").font(.subheadline).foregroundColor(Color("TextSecondary"))
        }
    }

    // MARK: Vendor step

    private var pastesBack: Bool { login?.needsCode == true }

    @ViewBuilder
    private var vendorStep: some View {
        VStack(alignment: .leading, spacing: 10) {
            ConnStepStrip(steps: pastesBack ? ["Open the page", "Approve", "Paste the code"]
                                            : ["Open the page", "Confirm", "Done"],
                          at: opened ? (pastesBack ? 2 : 1) : 0)
            if let code = login?.code {
                HStack(spacing: 10) {
                    Text(code)
                        .font(.title2.weight(.semibold).monospaced())
                        .foregroundColor(Color("TextPrimary"))
                        .textSelection(.enabled)
                        .accessibilityLabel("Code \(code.map(String.init).joined(separator: " "))")
                    Button { copy(code) } label: {
                        Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                    }
                    .buttonStyle(ConnQuietButtonStyle())
                    .frame(minHeight: 44)
                }
                Text("We copy the code when you tap Open. Enter it on the sign-in page.")
                    .font(.footnote).foregroundColor(Color("TextSecondary")).fixedSize(horizontal: false, vertical: true)
            } else if pastesBack {
                Text("Sign in with \(existing?.title ?? "the account you want to add"), copy the code the page shows, then come back and press Paste.")
                    .font(.footnote).foregroundColor(Color("TextSecondary")).fixedSize(horizontal: false, vertical: true)
            }
            if submitting {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Checking the code…").font(.footnote).foregroundColor(Color("TextSecondary"))
                }
            } else {
                HStack(spacing: 8) {
                    if pastesBack, opened {
                        // System paste button: no "Allow Paste" prompt.
                        PasteButton(payloadType: String.self) { strings in
                            let pasted = strings.first ?? ""
                            Task { @MainActor in await submit(pasted) }
                        }
                        .buttonBorderShape(.capsule)
                        .labelStyle(.titleAndIcon)
                        .tint(Color("TextPrimary"))
                    }
                    openButton
                }
                .frame(minHeight: 44)
            }
            if let codeError {
                Text(codeError).font(.footnote).foregroundColor(Theme.statusError)
            } else if login?.url == nil {
                Text("Waiting for the sign-in link from your computer…")
                    .font(.footnote).foregroundColor(Color("TextSecondary"))
            } else if opened, !pastesBack {
                Text("Waiting for you to finish. This closes by itself.")
                    .font(.footnote).foregroundColor(Color("TextSecondary"))
            }
        }
        .padding(12)
        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
    }

    private var openButton: some View {
        Button {
            Haptics.light()
            if let code = login?.code { copy(code) }
            if let url = login?.url.flatMap(URL.init(string:)) { openURL(url) }
            opened = true
        } label: {
            Label(opened ? "Open the page again" : "Open the sign-in page", systemImage: "arrow.up.right.square")
        }
        .buttonStyle(opened ? AnyButtonStyle(ConnQuietButtonStyle()) : AnyButtonStyle(ConnPrimaryButtonStyle()))
        .disabled(login?.url == nil)
    }

    private func copy(_ code: String) {
        UIPasteboard.general.string = code
        copied = true
    }

    // MARK: Calls

    private func start() {
        let name = trimmed
        guard phase == .name, existing != nil || !name.isEmpty else { return }
        guard existing != nil || (name.count <= 60 && name.lowercased() != "default") else {
            nameError = "Use another name, up to 60 characters."
            return
        }
        nameError = nil
        codeError = nil
        opened = false
        copied = false
        login = nil
        phase = .starting
        let closed = closed, provider = provider
        if let existing {
            signInAgain(existing.id)
            return
        }
        Task {
            do {
                let result = try await ThreadAccountsClient.add(provider: provider, label: name)
                guard let account = result.account else {
                    phase = .failed(result.status == "not_installed"
                                    ? "\(toolName) isn't installed on that computer. Install it there, then try again."
                                    : "The sign-in could not start. Try again.")
                    return
                }
                if closed.value {
                    await ThreadAccountsClient.discardUnfinished(provider: provider, account: account.id)
                    return
                }
                login = result.login
                phase = .vendor
                createdId = account.id
                accountId = account.id
                attempt += 1
            } catch where ThreadAccountsClient.status(error) == 409 && !isComputeGateRefusal(error) {
                nameError = "You already have an account with that name."
                phase = .name
            } catch {
                phase = .failed(Self.message(error))
            }
        }
    }

    private static func message(_ error: Error) -> String {
        error as? ThreadAccountError == .updateNeeded ? ThreadAccountError.updateText : FriendlyErrorMessage.from(error)
    }

    private func signInAgain(_ id: String) {
        Task {
            do {
                let result = try await ThreadAccountsClient.signInAgain(provider: provider, account: id)
                if result.status == "not_installed" {
                    phase = .failed("\(toolName) isn't installed on that computer. Install it there, then try again.")
                    return
                }
                // The default login's route answers this instead of a 409.
                if result.status == "already_connected" || result.status == "connected" {
                    throw ThreadAccountError.alreadySignedIn
                }
                login = result.login
                phase = .vendor
                accountId = id
                attempt += 1
            } catch ThreadAccountError.alreadySignedIn {
                onChanged()
                dismiss()
            } catch where ThreadAccountsClient.status(error) == 404 {
                onUnsupported()
                dismiss()
            } catch {
                phase = .failed(Self.message(error))
            }
        }
    }

    /// Every 2 s until the computer reports the sign-in done or failed. A
    /// read can fail while the person is in Safari, so one failure is no end.
    private func poll() async {
        guard let accountId else { return }
        while !Task.isCancelled, phase == .vendor {
            try? await Task.sleep(for: .seconds(2))
            guard !Task.isCancelled,
                  let now = try? await ThreadAccountsClient.signInStatus(provider: provider, account: accountId),
                  !Task.isCancelled else { continue }
            if let next = now.login { login = next }
            if now.status == "success" {
                phase = .done
                createdId = nil
                Haptics.success()
                onChanged()
            } else if now.status == "failed" {
                phase = .failed("The sign-in didn't finish. Try again.")
                Haptics.error()
                if let created = createdId {
                    createdId = nil
                    await ThreadAccountsClient.discardUnfinished(provider: provider, account: created)
                }
            }
        }
    }

    private func submit(_ raw: String) async {
        let code = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let accountId, !code.isEmpty else {
            codeError = "The clipboard has no code. Copy it from the page and try again."
            return
        }
        codeError = nil
        submitting = true
        defer { submitting = false }
        do {
            try await ThreadAccountsClient.submitCode(provider: provider, account: accountId, code: code)
        } catch {
            codeError = "That code didn't work. Copy it again and press Paste."
        }
    }

    /// Closed before the sign-in ended: don't leave an empty new account
    /// behind. An account that was already there is only read again.
    private func discard() {
        closed.value = true
        guard phase != .done, accountId != nil else { return }
        let provider = provider, created = createdId
        Task {
            if let created { await ThreadAccountsClient.discardUnfinished(provider: provider, account: created) }
            onChanged()
        }
    }
}
