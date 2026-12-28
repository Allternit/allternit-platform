import SwiftUI
import UIKit

/*
 * Computers: Quick connect + Add a computer (Shell IA 12-04, step I6;
 * DECISIONS "ACI = More", O3, O5; web W7 QuickConnectField/AddComputerSheet,
 * Android A6 AciAddComputerSheet.kt). One field splits live into User / Host /
 * Port chips plus the vault Key. Save & connect saves the host on the user's
 * computer (runtime POST /api/v1/ssh-connections, which also lists it as a
 * `computers` row) and connects (POST /:id/connect), showing every real
 * answer: connected, auth_failed (one-time password + Copy public key),
 * unreachable, host_key_changed (both fingerprints) and request errors.
 * Found on your network and Import ~/.ssh/config read that computer only,
 * and only while the sheet is open; a 404/401 turns their tile off with the
 * reason. Every call goes through SSHConnectionsClient (the runtime relay).
 */

// MARK: - Saved servers in the console (decision O5)

enum ACISavedServers {
    static let group = "Your servers"
    static let label = "Your server"
    static let noRuntime = "No Allternit runtime on this computer"

    private static let statusWords = ["running": "online", "stopped": "stopped", "error": "error", "creating": "starting"]

    /// A runtime saved SSH server as a console row (web `savedServerRow`).
    static func row(_ s: SSHSavedServer) -> ACIComputersClient.ConsoleComputer {
        ACIComputersClient.ConsoleComputer(
            savedServerId: s.id, name: s.name, region: s.region, os: s.os ?? "SSH",
            address: s.host, status: statusWords[s.status] ?? s.status,
            aliases: s.nativeId.map { [$0] } ?? []
        )
    }

    /// Cloud console rows plus the saved SSH servers (web `mergeSavedServers`).
    /// A server is left out when the cloud list already has it (its id or
    /// native id is a cloud row's id or alias), and saved rows that share a
    /// native id appear once.
    static func merge(cloud: [ACIComputersClient.ConsoleComputer],
                      saved: [ACIComputersClient.ConsoleComputer]) -> [ACIComputersClient.ConsoleComputer] {
        guard !saved.isEmpty else { return cloud }
        var known = Set<String>()
        for row in cloud { known.insert(row.id); known.formUnion(row.aliases) }
        var extra: [ACIComputersClient.ConsoleComputer] = []
        for row in saved {
            let keys = [row.id] + row.aliases
            if keys.contains(where: known.contains) { continue }
            known.formUnion(keys)
            extra.append(row)
        }
        return cloud + extra
    }

    static func isSaved(_ row: ACIComputersClient.ConsoleComputer) -> Bool { row.group == group }
}

extension ACIComputersClient.ConsoleComputer {
    /// A host saved over SSH on the user's computer: no Allternit runtime, no
    /// cloud metrics, so no sample and no runtime id.
    init(savedServerId id: String, name: String, region: String?, os: String,
         address: String?, status: String, aliases: [String]) {
        self.id = id
        kind = "paired"
        group = ACISavedServers.group
        self.name = name
        provider = ACISavedServers.label
        self.region = region
        self.os = os
        osFamily = ""
        self.address = address
        reach = "ssh"
        self.status = status
        lastSample = nil
        servicesCount = nil
        lastBackupAt = nil
        runtimeId = nil
        self.aliases = aliases
        pairedId = nil
        hardwareModel = nil
    }
}

// MARK: - Quick connect

/// The Quick connect field above the console: typing `user@host[:port]`
/// parses live; Connect opens the add sheet with it.
struct ACIQuickConnectField: View {
    var onConnect: (String) -> Void
    @State private var text = ""

    var body: some View {
        let parsed = HostParse.parse(text)
        HStack(spacing: 8) {
            Image(systemName: "terminal")
                .font(.system(size: 16))
                .foregroundColor(Color("TextSecondary"))
                .accessibilityHidden(true)
            TextField("", text: $text, prompt: Text("Quick connect: user@host").foregroundColor(Color("TextTertiary")))
                .font(.system(size: 15, design: .monospaced))
                .foregroundColor(Color("TextPrimary"))
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit { go(parsed) }
                .accessibilityLabel("Quick connect")
                .accessibilityIdentifier("aciQuickConnectField")
            if let parsed {
                Button { go(parsed) } label: {
                    Text("Connect")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundColor(Color("OnAccent"))
                        .padding(.horizontal, 14)
                        .frame(minHeight: 40)
                        .background(Color("AccentPrimary"))
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Connect to \(parsed.host)")
                .accessibilityIdentifier("aciQuickConnectGo")
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, 6)
        .frame(minHeight: 52)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
        .padding(.vertical, 10)
        .accessibilityIdentifier("aciQuickConnect")
    }

    private func go(_ parsed: HostParse.Parsed?) {
        guard parsed != nil else { return }
        Haptics.light()
        onConnect(text.trimmingCharacters(in: .whitespacesAndNewlines))
        text = ""
    }
}

// MARK: - Add a computer

/// "Add a computer": a pairing code with the steps per OS (Control plan C1),
/// the one field + chips, Save & connect with every real state, Found on
/// your network, and the one-tap tiles (Import ~/.ssh/config, Pair, Cloud).
/// `onSaved` re-reads the console list after a host is saved or a computer
/// pairs; Pair scrolls to the code; `onCloud` closes this sheet and opens the
/// hosted-computer flow.
struct ACIAddComputerSheet: View {
    let initial: String
    var onSaved: () -> Void = {}
    var onCloud: () -> Void = {}

    private enum Load<T> {
        case loading
        case ok(T)
        case off(SSHRuntimeOff)
    }

    private enum Phase { case idle, saving, connecting, done }

    private struct SavedHost: Equatable {
        let id: String
        let target: String
        let keyId: String?
    }

    @Environment(\.dismiss) private var dismiss
    private let api = SSHConnectionsClient()

    @State private var text = ""
    @State private var didSeed = false
    /// Name from ~/.ssh/config (its Host alias) while the field still holds that host.
    @State private var named: (value: String, alias: String)? = nil

    @State private var keys: Load<[SSHVaultKey]> = .loading
    @State private var keyId: String? = nil
    @State private var keyBusy = false
    @State private var keyError: String? = nil
    @State private var found: Load<[SSHFoundComputer]> = .loading
    @State private var scanNonce = 0
    @State private var config: Load<SSHConfigHosts> = .loading
    @State private var configNonce = 0
    @State private var importOpen = false

    @State private var phase: Phase = .idle
    @State private var saved: SavedHost? = nil
    @State private var result: SSHConnectAnswer? = nil
    @State private var requestError: String? = nil
    /// The one-time password: lives only in this field until it is sent, then cleared. Never stored or logged.
    @State private var otp = ""
    @State private var copy: (ok: Bool, words: String)? = nil
    /// Trust new key: the confirm step is open / its request is running / the 409 it got.
    @State private var trustConfirm = false
    @State private var trustBusy = false
    @State private var trustRefused: (message: String, seen: String?, given: String?, trusted: String?)? = nil

    private var parsed: HostParse.Parsed? { HostParse.parse(text) }
    private var target: String { parsed.map(HostParse.target) ?? "" }
    private var busy: Bool { phase == .saving || phase == .connecting }
    /// A new target or key means a new saved host; the old answer no longer applies.
    private var current: SavedHost? {
        guard let saved, saved.target == target, saved.keyId == keyId else { return nil }
        return saved
    }
    private var shown: SSHConnectAnswer? { current != nil ? result : nil }

    /// Opened from the Add pill (empty field): pairing with a code leads; from
    /// Quick connect (a host typed) the SSH field leads and pairing follows.
    private var pairFirst: Bool { initial.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        ScrollViewReader { proxy in
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                header
                if pairFirst {
                    pairSection
                    sectionLabel("Or connect over SSH")
                }
                field
                if !text.trimmingCharacters(in: .whitespaces).isEmpty && parsed == nil {
                    Text("Type a host, like deploy@box.example.com:2200.")
                        .font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
                }
                if let parsed {
                    chips(parsed)
                    if let keyError { errorLine(keyError) }
                    ACIPrimaryButton(title: saveTitle) { saveAndConnect() }
                        .opacity(busy ? 0.5 : 1)
                        .disabled(busy)
                        .accessibilityIdentifier("aciAddSaveConnect")
                }
                answer
                if shown?.success == true {
                    HStack { Spacer(); ACIPillButton(title: "Done") { dismiss() }.accessibilityIdentifier("aciAddDone") }
                }
                if !pairFirst {
                    sectionLabel("Pair with a code")
                    pairSection
                }
                sectionLabel("Found on your network")
                foundSection
                sectionLabel("One tap")
                tiles(proxy)
                if importOpen, case .ok(let cf) = config { importList(cf.hosts) }
            }
            .padding(.horizontal, 20)
            .padding(.top, 20)
            .padding(.bottom, 28)
        }
        }
        .scrollDismissesKeyboard(.interactively)
        .background(Color("BgPanel").ignoresSafeArea())
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .presentationCornerRadius(PolishTokens.sheetRadius)
        .accessibilityIdentifier("aciAddComputerSheet")
        .onAppear {
            guard !didSeed else { return }
            didSeed = true
            text = initial
        }
        // Scan and read only while the sheet is open (S0 §8: no background scanning).
        .task(id: scanNonce) {
            found = .loading
            found = await read { try await api.discover() }
        }
        .task(id: configNonce) {
            config = .loading
            config = await read { try await api.configHosts() }
        }
        .task {
            let r = await read { try await api.vaultKeys() }
            keys = r
            if case .ok(let list) = r { keyId = list.first?.id }
        }
    }

    private func read<T>(_ work: () async throws -> T) async -> Load<T> {
        do { return .ok(try await work()) } catch is CancellationError { return .loading } catch { return .off(SSHConnectionsClient.off(error)) }
    }

    // MARK: Parts

    private var header: some View {
        HStack(alignment: .center) {
            Text("Add a computer")
                .font(.system(size: 22, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .accessibilityAddTraits(.isHeader)
            Spacer()
            Button { dismiss() } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 16))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 44, height: 44)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Close")
        }
    }

    private var field: some View {
        HStack(spacing: 8) {
            Image(systemName: "terminal")
                .font(.system(size: 16)).foregroundColor(Color("TextSecondary"))
                .accessibilityHidden(true)
            TextField("", text: Binding(get: { text }, set: edit),
                      prompt: Text("user@host, IP, or a name").foregroundColor(Color("TextTertiary")))
                .font(.system(size: 15, design: .monospaced))
                .foregroundColor(Color("TextPrimary"))
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit { saveAndConnect() }
                .disabled(busy)
                .accessibilityLabel("Computer address")
                .accessibilityIdentifier("aciAddField")
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 52)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPrimary")))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    private func chips(_ p: HostParse.Parsed) -> some View {
        TeachChipFlow(spacing: 6) {
            chip("User", p.user)
            chip("Host", p.host)
            chip("Port", String(p.port))
            keyChip
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("aciAddChips")
    }

    /// Key chip: a picker over the vault keys, Create a vault key when there are none, or password only.
    @ViewBuilder
    private var keyChip: some View {
        switch keys {
        case .loading:
            chip("Key", "…", mono: false)
        case .ok(let list) where !list.isEmpty:
            Menu {
                ForEach(list) { k in
                    Button("\(k.name) · vault") { keyId = k.id }
                }
            } label: {
                chip("Key", "\(list.first { $0.id == keyId }?.name ?? list[0].name) · vault", mono: false)
            }
            .disabled(busy)
            .accessibilityIdentifier("aciAddChipKey")
        case .ok:
            Button { createKey() } label: {
                chip("Key", keyBusy ? "Creating key…" : "Create a vault key", mono: false)
            }
            .buttonStyle(.plain)
            .disabled(keyBusy || busy)
            .accessibilityIdentifier("aciAddChipKey")
        case .off:
            chip("Key", "none, password only", mono: false)
        }
    }

    private func chip(_ k: String, _ v: String, mono: Bool = true) -> some View {
        HStack(spacing: 4) {
            if k == "Key" {
                Image(systemName: "key").font(.system(size: 11)).foregroundColor(Color("TextTertiary"))
            }
            Text(k).font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
            Text(v)
                .font(.system(size: 13, weight: .medium, design: mono ? .monospaced : .default))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .padding(.horizontal, 9)
        .frame(minHeight: 32)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("FillNeutral")))
        .accessibilityElement(children: .combine)
    }

    private var saveTitle: String {
        switch phase {
        case .saving: return "Saving…"
        case .connecting: return "Connecting…"
        default: return shown?.success == true ? "Connect again" : "Save & connect"
        }
    }

    // MARK: The answer

    @ViewBuilder
    private var answer: some View {
        if let requestError {
            stateCard("aciAddStateError") { warn(requestError, Theme.statusError) }
        } else if busy, let p = parsed {
            stateCard("aciAddStateBusy") {
                Text(phase == .saving ? "Saving \(p.user)@\(p.host)…" : "Connecting to \(p.host)… this can take up to 8 seconds.")
                    .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            }
        } else if let r = shown {
            resultCard(r, host: parsed?.host ?? "", hasKey: current?.keyId != nil)
        }
    }

    @ViewBuilder
    private func resultCard(_ r: SSHConnectAnswer, host: String, hasKey: Bool) -> some View {
        if r.success {
            stateCard("aciAddStateConnected") {
                HStack(spacing: 8) {
                    Image(systemName: "checkmark.circle.fill").foregroundColor(Theme.statusSuccess)
                    Text("Connected to \(host)")
                        .font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                }
                if let m = r.message { Text(m).font(.system(size: 14)).foregroundColor(Color("TextSecondary")) }
                if r.keyInstalled && r.message == nil {
                    Text("Your public key was added to ~/.ssh/authorized_keys on the host.")
                        .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                }
                if let f = r.fingerprint { mono("Host key \(f)") }
                Text("It is listed in Computers as “\(ACISavedServers.label)”.")
                    .font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
            }
        } else if r.status == "auth_failed" || (r.status == "error" && !hasKey) {
            stateCard("aciAddStateAuthFailed") {
                warn(r.error ?? "", Theme.statusWarning)
                if let f = r.fingerprint { mono("Host key \(f)") }
                Text("Sign in once with the host’s password. "
                     + (hasKey ? "Allternit adds your vault key to the host, so next time the key signs in."
                               : "Pick a vault key first if you want the key added for next time.")
                     + " The password is not saved.")
                    .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
                SecureField("", text: $otp, prompt: Text("Password for this sign-in only").foregroundColor(Color("TextTertiary")))
                    .textContentType(.password)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .privacySensitive()
                    .submitLabel(.go)
                    .onSubmit { signInOnce() }
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("BgPrimary")))
                    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                    .accessibilityLabel("Password for this sign-in only")
                    .accessibilityIdentifier("aciAddOtp")
                HStack(spacing: 8) {
                    ACIPillButton(title: "Sign in once") { signInOnce() }
                        .opacity(otp.isEmpty ? 0.45 : 1)
                        .disabled(otp.isEmpty)
                        .accessibilityIdentifier("aciAddSignInOnce")
                    if hasKey {
                        ACIPillButton(title: "Copy public key") { copyPublicKey() }
                            .accessibilityIdentifier("aciAddCopyKey")
                    }
                }
                if let copy {
                    if copy.ok {
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Image(systemName: "checkmark").font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                            Text(copy.words).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                        }
                    } else {
                        mono(copy.words, secondary: true)
                    }
                }
                ACIPillButton(title: "Try again") { saveAndConnect() }.accessibilityIdentifier("aciAddRetry")
            }
        } else if r.status == "host_key_changed" {
            stateCard("aciAddStateHostKeyChanged") {
                warn(r.error ?? "", Theme.statusError)
                if let f = r.fingerprint { mono("Seen now \(f)", secondary: true) }
                if let f = r.expectedFingerprint { mono("Trusted \(f)") }
                if let t = trustRefused {
                    warn(t.message, Theme.statusError)
                    if let f = t.seen { mono("Server showed \(f)", secondary: true) }
                    if let f = t.given { mono("You trusted \(f)") }
                    if let f = t.trusted { mono("Pinned \(f)") }
                }
                if trustConfirm, let seen = r.fingerprint {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Trust the new key for \(host)?")
                            .font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                        mono("New \(seen)", secondary: true)
                        if let f = r.expectedFingerprint { mono("Trusted until now \(f)") }
                        Text("Only trust it if you changed this server’s key.")
                            .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                            .fixedSize(horizontal: false, vertical: true)
                        HStack(spacing: 8) {
                            ACIPillButton(title: trustBusy ? "Trusting…" : "Trust new key") { trustNewKey(seen) }
                                .disabled(trustBusy)
                                .accessibilityIdentifier("aciAddTrustConfirm")
                            ACIPillButton(title: "Cancel") { trustConfirm = false }
                                .disabled(trustBusy)
                                .accessibilityIdentifier("aciAddTrustCancel")
                        }
                    }
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("aciAddTrustConfirmCard")
                } else {
                    HStack(spacing: 8) {
                        if r.fingerprint != nil {
                            ACIPillButton(title: "Trust new key") { trustRefused = nil; trustConfirm = true }
                                .accessibilityIdentifier("aciAddTrustNewKey")
                        }
                        ACIPillButton(title: "Try again") { saveAndConnect() }.accessibilityIdentifier("aciAddRetry")
                    }
                }
            }
        } else {
            stateCard(r.status == "unreachable" ? "aciAddStateUnreachable" : "aciAddStateError") {
                warn(r.error ?? "", r.status == "unreachable" ? Theme.statusWarning : Theme.statusError)
                if let f = r.fingerprint { mono("Host key \(f)") }
                ACIPillButton(title: "Try again") { saveAndConnect() }.accessibilityIdentifier("aciAddRetry")
            }
        }
    }

    // MARK: Found + one tap

    @ViewBuilder
    private var foundSection: some View {
        switch found {
        case .loading:
            Text("Looking on your network…")
                .font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
                .accessibilityIdentifier("aciAddFoundScanning")
        case .off(let off):
            VStack(alignment: .leading, spacing: 8) {
                Text(off.message).font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("aciAddFoundOff")
                if !off.turnedOff { ACIPillButton(title: "Scan again") { scanNonce += 1 } }
            }
        case .ok(let list) where list.isEmpty:
            VStack(alignment: .leading, spacing: 8) {
                Text("Nothing found. Computers with Remote Login (SSH) turned on show up here.")
                    .font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
                    .accessibilityIdentifier("aciAddFoundEmpty")
                ACIPillButton(title: "Scan again") { scanNonce += 1 }
            }
        case .ok(let list):
            VStack(spacing: 0) {
                ForEach(list) { comp in
                    pickRow(icon: "desktopcomputer", title: comp.name,
                            sub: [comp.host, comp.address, comp.port != HostParse.defaultPort ? "port \(comp.port)" : nil]
                                .compactMap { $0 }.joined(separator: " · ")) {
                        edit(HostParse.format(user: nil, host: comp.host, port: comp.port))
                    }
                    .accessibilityIdentifier("aciAddFoundRow")
                }
            }
        }
    }

    /// Pairing code, per-OS steps, download link and the waiting state (Control plan C1).
    private var pairSection: some View {
        ACIPairCodeSection(onPaired: onSaved)
            .id("aciAddPairSection")
    }

    private func tiles(_ proxy: ScrollViewProxy) -> some View {
        HStack(alignment: .top, spacing: 8) {
            importTile
            // The code is in this sheet now: Pair scrolls to it.
            tile(icon: "link", title: "Pair", sub: "a Mac or PC with a code", enabled: true) {
                withAnimation(PolishTokens.sheet) { proxy.scrollTo("aciAddPairSection", anchor: .top) }
            }
            .accessibilityIdentifier("aciAddTilePair")
            tile(icon: "cloud", title: "Cloud", sub: "Get a hosted computer", enabled: true) {
                dismiss(); onCloud()
            }
            .accessibilityIdentifier("aciAddTileCloud")
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private var importTile: some View {
        Group {
            switch config {
            case .loading:
                tile(icon: "doc.text", title: "Import", sub: "Reading ~/.ssh/config…", enabled: false, action: nil)
            case .off(let off):
                tile(icon: "doc.text", title: "Import", sub: off.message, enabled: !off.turnedOff,
                     action: off.turnedOff ? nil : { configNonce += 1 })
            case .ok(let cf) where !cf.found || cf.hosts.isEmpty:
                tile(icon: "doc.text", title: "Import",
                     sub: cf.found ? "No hosts in ~/.ssh/config." : "No ~/.ssh/config on your computer.", enabled: false, action: nil)
            case .ok(let cf):
                tile(icon: "doc.text", title: "Import",
                     sub: "~/.ssh/config · \(cf.hosts.count) \(cf.hosts.count == 1 ? "host" : "hosts")", enabled: true) {
                    importOpen.toggle()
                }
            }
        }
        .accessibilityIdentifier("aciAddTileImport")
    }

    private func importList(_ hosts: [SSHConfigHost]) -> some View {
        VStack(spacing: 0) {
            ForEach(hosts) { h in
                let value = HostParse.format(user: h.user, host: h.hostname, port: h.port)
                pickRow(icon: nil, title: h.alias, sub: value) {
                    edit(value)
                    named = (value, h.alias)
                    importOpen = false
                }
                .accessibilityIdentifier("aciAddImportRow")
            }
        }
        .padding(.horizontal, 10)
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .accessibilityIdentifier("aciAddImportList")
    }

    private func tile(icon: String, title: String, sub: String, enabled: Bool, action: (() -> Void)?) -> some View {
        Button { action?() } label: {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    Image(systemName: icon).font(.system(size: 13)).foregroundColor(Color("TextPrimary"))
                    Text(title).font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                }
                Text(sub)
                    .font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                    .fixedSize(horizontal: false, vertical: true)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(10)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .opacity(enabled ? 1 : 0.7)
        }
        .buttonStyle(.plain)
        .disabled(!enabled || action == nil)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(title), \(sub)")
    }

    private func pickRow(icon: String?, title: String, sub: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                if let icon {
                    Image(systemName: icon).font(.system(size: 16)).foregroundColor(Color("TextSecondary"))
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.system(size: 15)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                    Text(sub).font(.system(size: 12, design: .monospaced)).foregroundColor(Color("TextTertiary")).lineLimit(1)
                }
                Spacer(minLength: 0)
                Image(systemName: "plus").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            }
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(busy)
        .accessibilityLabel("Use \(title), \(sub)")
    }

    private func sectionLabel(_ text: String) -> some View {
        Text(text.uppercased())
            .font(.system(size: 11, design: .monospaced))
            .tracking(0.8)
            .foregroundColor(Color("TextTertiary"))
            .padding(.top, 8)
            .accessibilityAddTraits(.isHeader)
    }

    private func stateCard<C: View>(_ id: String, @ViewBuilder _ content: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 8) { content() }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(id)
    }

    private func warn(_ text: String, _ tint: Color) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 13)).foregroundColor(tint)
            Text(text).font(.system(size: 14)).foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func errorLine(_ text: String) -> some View {
        Text(text).font(.system(size: 13)).foregroundColor(Theme.statusError)
    }

    private func mono(_ text: String, secondary: Bool = false) -> some View {
        Text(text)
            .font(.system(size: 12, design: .monospaced))
            .foregroundColor(secondary ? Color("TextSecondary") : Color("TextTertiary"))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
    }

    // MARK: Actions

    private func edit(_ value: String) {
        text = value
        requestError = nil
        copy = nil
        if let n = named, n.value != value { named = nil }
    }

    private func createKey() {
        guard case .ok(let list) = keys else { return }
        keyBusy = true
        keyError = nil
        Task {
            do {
                if let k = try await api.createVaultKey() {
                    keys = .ok([k] + list)
                    keyId = k.id
                } else {
                    keyError = "Your computer made no key. Try again."
                }
            } catch {
                keyError = SSHConnectionsClient.off(error).message
            }
            keyBusy = false
        }
    }

    private func connect(_ id: String, password: String? = nil) async {
        trustConfirm = false
        trustRefused = nil
        phase = .connecting
        requestError = nil
        result = await api.connectAnswer(id: id, oneTimePassword: password)
        phase = .done
        onSaved()
    }

    /// Pin the key the server showed, then continue the connect flow with its answer.
    private func trustNewKey(_ fingerprint: String) {
        guard let host = current, !busy, !trustBusy else { return }
        trustBusy = true
        Task {
            // D2-13i: Face ID / passcode first, through the app lock's check (its cover stays down).
            switch await ACITrustOwnerCheck.run(host: parsed?.host ?? target) {
            case .passed: break
            case .cancelled: trustBusy = false; return
            case .blocked(let message): trustRefused = (message, nil, nil, nil); trustBusy = false; return
            }
            switch await api.trustHostKey(id: host.id, fingerprint: fingerprint) {
            case .answer(let a):
                trustRefused = nil
                trustConfirm = false
                result = a
                phase = .done
                onSaved()
            case .refused(let message, let seen, let given, let trusted):
                trustConfirm = false
                trustRefused = (message, seen, given, trusted)
            case .failed(let message):
                trustConfirm = false
                trustRefused = (message, nil, nil, nil)
            }
            trustBusy = false
        }
    }

    private func saveAndConnect() {
        guard let p = parsed, !busy else { return }
        Haptics.light()
        if let existing = current {
            copy = nil
            Task { await connect(existing.id) }
            return
        }
        let keyAtSave = keyId
        let targetAtSave = target
        let name = named.flatMap { $0.value == text ? $0.alias : nil } ?? p.host
        phase = .saving
        requestError = nil
        result = nil
        copy = nil
        Task {
            do {
                let id = try await api.saveHost(name: name, parsed: p, keyId: keyAtSave)
                saved = SavedHost(id: id, target: targetAtSave, keyId: keyAtSave)
                await connect(id)
            } catch {
                phase = .idle
                requestError = SSHConnectionsClient.off(error).message
            }
        }
    }

    private func signInOnce() {
        guard let host = current, !otp.isEmpty, !busy else { return }
        let password = otp
        otp = "" // never kept after it is sent
        Task { await connect(host.id, password: password) }
    }

    private func copyPublicKey() {
        guard let id = current?.keyId ?? keyId else { return }
        Task {
            do {
                let key = try await api.publicKey(id: id)
                if key.isEmpty {
                    copy = (false, "This key has no public part.")
                } else {
                    UIPasteboard.general.string = key
                    copy = (true, "Public key copied. Add it to ~/.ssh/authorized_keys on the host, then Try again.")
                }
            } catch {
                copy = (false, SSHConnectionsClient.off(error).message)
            }
        }
    }
}

// MARK: - Pair with a code

/// "Pair a Mac or PC": a single-use code from `POST /api/v1/computers/pairing-codes`
/// (valid 10 minutes) with Copy, the steps for macOS / Windows / Linux, the
/// download link with requirements, and a waiting line that turns into
/// "Paired" when `GET /api/v1/computers/paired` lists a new computer. It reads
/// only while the sheet is open.
struct ACIPairCodeSection: View {
    var onPaired: () -> Void = {}

    enum OS: String, CaseIterable, Identifiable {
        case macOS, Windows, Linux
        var id: String { rawValue }
    }

    @State private var os: OS = .macOS
    @State private var code: ACIComputersClient.PairingCode? = nil
    @State private var error: String? = nil
    @State private var nonce = 0
    @State private var copied = false
    @State private var paired: ACIComputersClient.PairedComputer? = nil
    @State private var now = Date()

    private var expired: Bool { code?.expiryDate.map { $0 <= now } ?? false }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(expiryLine).font(.system(size: 12)).foregroundColor(Color("TextTertiary"))
            codeRow
            osPicker
            steps
            downloadLine
            statusLine
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("FillNeutral")))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("aciAddPairCode")
        .task(id: nonce) { await mint() }
        .task(id: code?.code) { await watch() }
    }

    private var expiryLine: String {
        guard let date = code?.expiryDate else { return "Pairing code · valid for 10 minutes" }
        let left = Int(date.timeIntervalSince(now) / 60)
        if left <= 0 { return "Pairing code · expired" }
        return left >= 9 ? "Pairing code · valid for 10 minutes" : "Pairing code · \(left + 1) min left"
    }

    private var codeRow: some View {
        HStack(spacing: 8) {
            if let code {
                Text(code.code)
                    .font(.system(size: 17, weight: .medium, design: .monospaced))
                    .tracking(2)
                    .foregroundColor(expired ? Color("TextTertiary") : Color("TextPrimary"))
                    .textSelection(.enabled)
                    .accessibilityLabel("Pairing code \(code.code.map(String.init).joined(separator: " "))")
                Spacer(minLength: 8)
                if expired {
                    Button("New code") { nonce += 1 }.font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                } else {
                    Button(copied ? "Copied" : "Copy") {
                        UIPasteboard.general.string = code.code
                        Haptics.light()
                        copied = true
                    }
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .accessibilityIdentifier("aciAddPairCopy")
                }
            } else if let error {
                Text(error).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                Button("Try again") { nonce += 1 }.font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            } else {
                Text("Getting a code…").font(.system(size: 14)).foregroundColor(Color("TextTertiary"))
                Spacer()
            }
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 48)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPrimary")))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    private var osPicker: some View {
        HStack(spacing: 4) {
            ForEach(OS.allCases) { item in
                Button { os = item } label: {
                    Text(item.rawValue)
                        .font(.system(size: 13, weight: os == item ? .semibold : .regular))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 32)
                        .background(RoundedRectangle(cornerRadius: 8).fill(os == item ? Color("BgPrimary") : Color.clear))
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(os == item ? .isSelected : [])
            }
        }
        .padding(3)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color("TextPrimary").opacity(0.05)))
    }

    private var stepLines: [String] {
        switch os {
        case .macOS:
            return ["Install Allternit Desktop for macOS.",
                    "Click the Allternit icon in the menu bar, then Remote control, then Enter code.",
                    "Allow Screen Recording and Accessibility when macOS asks."]
        case .Windows:
            return ["Install Allternit Desktop for Windows.",
                    "Click the Allternit icon in the tray, then Remote control, then Enter code.",
                    "Allow the Windows prompt for input control."]
        case .Linux:
            return ["Install: \(code?.installCommand ?? "npm install -g @allternit/gizzi-code")",
                    "Run: \(code?.codeCommand ?? "allternit computer pair <code>")",
                    "Keep it running: allternit computers serve"]
        }
    }

    private var steps: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(stepLines.enumerated()), id: \.offset) { i, line in
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text("\(i + 1)")
                        .font(.system(size: 11, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                        .frame(width: 20, height: 20)
                        .background(Circle().fill(Color("BgPrimary")))
                    Text(line)
                        .font(.system(size: 13.5, design: os == .Linux && i < 2 ? .monospaced : .default))
                        .foregroundColor(Color("TextPrimary"))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private var downloadLine: some View {
        (Text("Not installed? ")
         + Text("[Download Allternit Desktop](https://www.allternit.com/download)")
         + Text(" · macOS 14+, Windows 11, Ubuntu 22.04+"))
            .font(.system(size: 12))
            .foregroundColor(Color("TextTertiary"))
            .tint(Color("TextPrimary"))
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private var statusLine: some View {
        if let paired {
            HStack(spacing: 8) {
                Image(systemName: "checkmark.circle.fill").foregroundColor(Theme.statusSuccess)
                Text("Paired: \(paired.name). It shows in Computers now.")
                    .font(.system(size: 13.5, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            }
            .accessibilityIdentifier("aciAddPairDone")
        } else if code != nil && !expired {
            HStack(spacing: 8) {
                ControlPulseDot()
                Text("Waiting for the computer to enter the code…")
                    .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
            }
            .accessibilityIdentifier("aciAddPairWaiting")
        }
    }

    private func mint() async {
        copied = false
        error = nil
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") {
            let exp = ISO8601DateFormatter().string(from: Date().addingTimeInterval(600))
            code = .init(code: "7K2Q-9XPM", expiresAt: exp, codeCommand: "allternit computer pair 7K2Q-9XPM",
                         installCommand: "npm install -g @allternit/gizzi-code")
            return
        }
        #endif
        do { code = try await ACIComputersClient.shared.createPairingCode() }
        catch is CancellationError { }
        catch { self.error = (error as? LocalizedError)?.errorDescription ?? "Couldn't get a pairing code." }
    }

    /// Polls the paired list every 3 s while the code is live; a new id means it worked.
    private func watch() async {
        guard code != nil else { return }
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") { return }
        #endif
        let before = Set(((try? await ACIComputersClient.shared.listPaired()) ?? []).map(\.id))
        while !Task.isCancelled, paired == nil {
            try? await Task.sleep(for: .seconds(3))
            now = Date()
            if expired { return }
            if let list = try? await ACIComputersClient.shared.listPaired(),
               let fresh = list.first(where: { !before.contains($0.id) }) {
                Haptics.success()
                paired = fresh
                onPaired()
            }
        }
    }
}
