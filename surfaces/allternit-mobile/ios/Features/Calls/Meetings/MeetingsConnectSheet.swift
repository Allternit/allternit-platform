import SwiftUI

/// "Connect your meetings": the one setup sheet behind Meetings' "+".
/// Zoom and Google Calendar (for Google Meet) connect through the same OAuth
/// flows as Settings; Teams has no backend yet, so its row says so instead of
/// pretending. "Paste a call link" sits last and swaps the sheet's content
/// (the parent owns the one sheet; there is no sheet inside this sheet).
struct MeetingsConnectSheet: View {
    let onPasteLink: () -> Void

    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var store = MeetingsStore.shared
    @State private var busy: Provider?
    @State private var teamsNote = false

    private enum Provider { case zoom, google }

    private var googleConnected: Bool { store.connections.contains { $0.provider == "google" } }
    private var zoomConnected: Bool { store.zoomConnected == true }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Connect your meetings")
                        .font(.system(size: 22, weight: .bold))
                        .foregroundColor(Color("TextPrimary"))
                        .accessibilityAddTraits(.isHeader)
                    Text("Gizzi joins the calls on your calendars and from your accounts.")
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                MeetingRoundButton(systemImage: "xmark", label: "Close") { dismiss() }
            }
            .padding(.bottom, 16)

            VStack(spacing: 0) {
                row(logo: "applogo-zoom", title: "Zoom", detail: zoomConnected ? "Connected" : "Not connected",
                    connected: zoomConnected, working: busy == .zoom, id: "meetingsConnectZoomRow") {
                    busy = .zoom
                    Task { await store.connectZoom(); busy = nil }
                }
                Divider().padding(.leading, 60)
                row(logo: "applogo-googlemeet", title: "Google Meet", detail: googleConnected ? "Connected via Google Calendar" : "Via Google Calendar",
                    connected: googleConnected, working: busy == .google, id: "meetingsConnectGoogleRow") {
                    busy = .google
                    Task { await store.connectGoogle(); busy = nil }
                }
                Divider().padding(.leading, 60)
                row(logo: "applogo-microsoftteams", title: "Microsoft Teams", detail: "Not available yet",
                    connected: false, working: false, id: "meetingsConnectTeamsRow") {
                    withAnimation(.easeOut(duration: 0.2)) { teamsNote = true }
                }
            }
            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("FillNeutral")))

            if teamsNote {
                Text("Teams arrives soon — paste a Teams link for now.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.horizontal, 4)
                    .padding(.top, 10)
                    .transition(.opacity)
                    .accessibilityIdentifier("meetingsTeamsNote")
            }

            Button {
                Haptics.light()
                onPasteLink()
            } label: {
                HStack(spacing: 12) {
                    Image(systemName: "link.badge.plus")
                        .font(.system(size: 17))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 36, height: 36)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Paste a call link").font(.system(size: 16, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                        Text("Send Gizzi to any Meet, Zoom or Teams call.")
                            .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                }
                .padding(.horizontal, 12).padding(.vertical, 12)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .padding(.top, 16)
            .accessibilityIdentifier("meetingsPasteLink")

            Spacer(minLength: 0)
        }
        .padding(EdgeInsets(top: 20, leading: 16, bottom: 16, trailing: 16))
        .background(Color("BgPrimary").ignoresSafeArea())
        .task { await store.loadConnections() }
    }

    private func row(logo: String, title: String, detail: String, connected: Bool, working: Bool,
                     id: String, action: @escaping () -> Void) -> some View {
        HStack(spacing: 12) {
            Image(logo)
                .resizable().scaledToFit()
                .frame(width: 28, height: 28)
                .frame(width: 36, height: 36)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: 16, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                HStack(spacing: 4) {
                    if connected {
                        Image(systemName: "checkmark.circle.fill").font(.system(size: 12)).foregroundColor(.green)
                    }
                    Text(detail).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                }
            }
            Spacer(minLength: 8)
            if working {
                ProgressView()
            } else if connected {
                Text("Connected")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
            } else {
                Button { Haptics.light(); action() } label: { Text("Connect").fixedSize() }
                    .buttonStyle(SettingsPrimaryButtonStyle())
                    .accessibilityIdentifier(id)
            }
        }
        .padding(12)
        .accessibilityElement(children: .contain)
    }
}
