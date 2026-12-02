import SwiftUI
import UIKit

/// The phone section chrome the drawer's list screens share (allternit-ai
/// src/fabric-session/phone/PhoneSectionChrome.tsx + phone.css): a top bar
/// with a round ☰, a centered title and a round filter button, and a
/// floating bottom bar with search and New. The list scrolls under both.
/// Projects, Artifacts and Automation Tasks use it; each screen keeps its own
/// data, filters and menus.

typealias LibraryLayout = OverviewLayout

/// Opens the shell drawer with the shell's spring.
@MainActor
func openLibraryDrawer(_ isSidebarOpen: Binding<Bool>) {
    Haptics.medium()
    withAnimation(.spring(response: 0.35, dampingFraction: 0.86, blendDuration: 0)) {
        isSidebarOpen.wrappedValue = true
    }
}

/// A filled 44pt circle (`.phone-round-btn` in the section head).
struct LibraryRoundButton: View {
    let icon: String
    let label: String
    var dot = false
    let action: () -> Void

    var body: some View {
        Button(action: action) { LibraryRoundLabel(icon: icon, dot: dot) }
            .buttonStyle(.plain)
            .accessibilityLabel(label)
    }
}

/// The round button's face, for use as a `Menu` label.
struct LibraryRoundLabel: View {
    let icon: String
    var dot = false

    var body: some View {
        Image(systemName: icon)
            .font(.system(size: 18, weight: .regular))
            .foregroundColor(Color("TextPrimary"))
            .frame(width: 44, height: 44)
            .background(Circle().fill(Color("FillNeutral")))
            .overlay(alignment: .topTrailing) {
                if dot {
                    Circle()
                        .fill(Color("TextPrimary"))
                        .frame(width: 7, height: 7)
                        .overlay(Circle().stroke(Color("BgPrimary"), lineWidth: 2))
                        .offset(x: -9, y: 9)
                }
            }
            .contentShape(Circle())
    }
}

/// ☰ (round) · centered title · filter slot (round). 52pt tall, 12pt sides.
struct LibrarySectionHeader<Filter: View>: View {
    var title: String?
    let onMenu: () -> Void
    @ViewBuilder var filter: () -> Filter

    var body: some View {
        ZStack {
            if let title {
                Text(title)
                    .font(.system(size: 17, weight: .semibold))
                    .tracking(-0.2)
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                    .padding(.horizontal, 56)
            }
            HStack {
                // Tap opens the drawer; hold fans the modes out (step 24).
                PhoneMenuButton(round: true, onOpen: onMenu)
                Spacer()
                filter()
            }
        }
        .frame(height: 52)
        .padding(.horizontal, 12)
        .background(Color("BgPrimary"))
    }
}

/// A plain ☰ bar (PhoneHeader with no title): Customize and an open project.
struct LibraryPlainHeader: View {
    let onMenu: () -> Void

    var body: some View {
        HStack {
            PhoneMenuButton(onOpen: onMenu)
            Spacer()
        }
        .frame(height: 52)
        .padding(.horizontal, 6)
        .background(Color("BgPrimary"))
    }
}

/// A checkmarked menu row (the web's `shortcut="✓"`).
struct LibraryMenuCheck: View {
    let title: String
    var icon: String? = nil
    var hint: String? = nil
    let checked: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            if checked {
                Label(hint.map { "\(title)  \($0)" } ?? title, systemImage: "checkmark")
            } else if let icon {
                Label(hint.map { "\(title)  \($0)" } ?? title, systemImage: icon)
            } else {
                Text(hint.map { "\(title)  \($0)" } ?? title)
            }
        }
    }
}

/// "now", "5m", "3h", "2d", "Mar 4" (useModeOverview shortAgo).
func libraryShortAgo(_ date: Date?, now: Date = Date()) -> String {
    guard let date else { return "" }
    let seconds = max(0, now.timeIntervalSince(date))
    if seconds < 60 { return "now" }
    if seconds < 3600 { return "\(Int(seconds / 60))m" }
    if seconds < 86_400 { return "\(Int(seconds / 3600))h" }
    if seconds < 7 * 86_400 { return "\(Int(seconds / 86_400))d" }
    return date.formatted(.dateTime.month(.abbreviated).day())
}

/// Parses the API's ISO-8601 and "YYYY-MM-DD HH:MM:SS" timestamps.
func libraryParseDate(_ raw: String?) -> Date? {
    guard let raw, !raw.isEmpty else { return nil }
    let iso = ISO8601DateFormatter()
    iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    if let date = iso.date(from: raw) { return date }
    iso.formatOptions = [.withInternetDateTime]
    if let date = iso.date(from: raw) { return date }
    let plain = DateFormatter()
    plain.locale = Locale(identifier: "en_US_POSIX")
    plain.timeZone = TimeZone(identifier: "UTC")
    plain.dateFormat = "yyyy-MM-dd HH:mm:ss"
    return plain.date(from: raw)
}
