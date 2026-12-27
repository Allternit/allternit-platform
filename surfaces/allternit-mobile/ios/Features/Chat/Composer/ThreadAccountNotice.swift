import SwiftUI

/// The account chip on the composer: the account this thread runs on, and a
/// menu to change it for this thread only.
struct ThreadAccountMenu: View {
    @ObservedObject var store: ThreadAccountsStore
    var label: String? = nil

    private var needsAttention: Bool { store.view?.paused == true || store.view?.approaching == true }

    var body: some View {
        Menu {
            Section("This thread only · Shares recent messages with that account") {
                ForEach(store.view?.accounts ?? []) { account in
                    Button { store.choose(account) } label: {
                        if account.id == store.view?.current { Label(account.title, systemImage: "checkmark") }
                        else { Text(account.title) }
                        Text(account.summary)
                    }
                    .disabled(!store.alternatives.contains(account))
                }
            }
        } label: {
            HStack(spacing: 4) {
                Circle().fill(needsAttention ? Theme.statusWarning : Color.green).frame(width: 6, height: 6)
                Text(store.saving ? "Switching…" : label ?? store.view?.currentAccount?.label ?? "Account")
                    .lineLimit(1).truncationMode(.middle)
                Image(systemName: "chevron.down").font(.system(size: 9))
            }
            .font(.system(size: 12, weight: .medium)).foregroundStyle(Color("TextPrimary"))
            .padding(.horizontal, 8).frame(height: 26).background(Color("FillNeutral"), in: Capsule())
            .frame(maxWidth: 124).fixedSize(horizontal: true, vertical: false).frame(minHeight: 44)
        }
        .disabled(store.saving)
    }
}

/// Above the composer when the thread's account is paused at its limit (offers
/// the other account) or close to it.
struct ThreadAccountNotice: View {
    @ObservedObject var store: ThreadAccountsStore

    var body: some View {
        if let label = store.continuingOn {
            card {
                Text("Continuing on \(label)").font(.subheadline.weight(.semibold)).foregroundStyle(Color("TextPrimary"))
                Text("Only this thread changed.").font(.footnote).foregroundStyle(Color("TextSecondary"))
            }
            .accessibilityElement(children: .combine)
        } else if let view = store.view, view.paused {
            paused(view)
        } else if let view = store.view, view.approaching {
            approaching(view)
        }
    }

    private func card<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 4) { content() }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(14)
            .background(Color("BgPrimary"), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Color("BorderSubtle")))
    }

    private func paused(_ view: ThreadAccounts) -> some View {
        let reset = view.resetDate.map { "resets at \($0.formatted(date: .omitted, time: .shortened))" }
        let line = [view.currentAccount?.title, reset].compactMap { $0 }.joined(separator: " · ")
        return card {
            VStack(alignment: .leading, spacing: 4) {
                Text(view.pausedTitle).font(.subheadline.weight(.semibold)).foregroundStyle(Color("TextPrimary"))
                if !line.isEmpty { Text(line).font(.footnote).foregroundStyle(Color("TextSecondary")) }
            }
            .accessibilityElement(children: .combine)
            if view.alternatives.count == 1, let other = view.alternatives.first {
                Button { store.choose(other) } label: {
                    Text(store.saving ? "Switching…" : "Continue on \(other.label)")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(Color("BgPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(Color("TextPrimary"), in: Capsule())
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .disabled(store.saving)
                .padding(.top, 8)
            } else {
                ThreadAccountMenu(store: store, label: "Switch account")
            }
            Text("Shares recent messages with that account.").font(.footnote).foregroundStyle(Color("TextSecondary"))
        }
    }

    private func approaching(_ view: ThreadAccounts) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "hourglass").foregroundStyle(Theme.statusWarning).accessibilityHidden(true)
            VStack(alignment: .leading) {
                Text("Nearing usage limit")
                if let time = view.resetDate {
                    Text("Resets at \(time, style: .time)").foregroundStyle(.secondary)
                }
            }
            .font(.caption)
            Spacer(minLength: 0)
            ThreadAccountMenu(store: store, label: "Switch account")
        }
        .padding(.horizontal, 10).padding(.vertical, 5)
        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12))
    }
}
