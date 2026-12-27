import SwiftUI

// A saved file with more than one version is a stack (web
// ArtifactVersionStack.tsx): its real preview on top, blank sheets behind. An
// old version's body can be large, so it is never loaded just to draw it.

extension ArtifactV2Summary {
    /// The versions of a file are for its owner and its editors.
    var isStack: Bool { currentVersion > 1 && (myAccess == "owner" || myAccess == "edit") }
    var versionCount: String { "\(currentVersion) versions" }
}

/// The picture of a stack: the preview on a sheet, two blank sheets behind it.
struct ArtifactStackSheets: View {
    let summary: ArtifactV2Summary
    let size: CGSize
    var radius: CGFloat = 10
    var angle: Double = 8
    /// How far the sheets behind sit to each side, as a share of the width.
    var spread: CGFloat = 0.28

    var body: some View {
        ZStack {
            blank.offset(x: -size.width * spread).rotationEffect(.degrees(-angle))
            blank.offset(x: size.width * spread).rotationEffect(.degrees(angle))
            ArtifactCardPreview(summary: summary)
                .frame(width: size.width, height: size.height)
                .background(Color("BgPanel"))
                .clipShape(shape)
                .overlay(shape.stroke(Color("BorderStrong"), lineWidth: 1))
                .shadow(color: .black.opacity(0.12), radius: 5, y: 3)
        }
        .accessibilityHidden(true)
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: radius, style: .continuous) }

    private var blank: some View {
        shape.fill(Color("BgPanel"))
            .overlay(shape.fill(Color("FillNeutral")))
            .overlay(shape.stroke(Color("BorderStrong"), lineWidth: 1))
            .frame(width: size.width, height: size.height)
    }
}

/// The version list a stack opens, latest first.
struct ArtifactVersionsSheet: View {
    let summary: ArtifactV2Summary
    /// nil = the latest, opened the normal way.
    let onPick: (Int?) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var versions: [ArtifactV2VersionInfo]?
    @State private var failed = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    Text(summary.versionCount)
                        .font(.footnote)
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.horizontal, 4)
                    // The latest opens while the older ones load, and when they can't.
                    row(versions?.first, isLatest: true)
                    ForEach((versions ?? []).dropFirst()) { row($0, isLatest: false) }
                    if failed {
                        HStack(spacing: 4) {
                            Text("Couldn’t load older versions.").foregroundColor(Color("TextSecondary"))
                            Button("Try again") { Task { await load() } }
                                .buttonStyle(.plain)
                                .foregroundColor(Color("TextPrimary"))
                                .underline()
                                .frame(minWidth: 44, minHeight: 44)
                        }
                        .font(.footnote)
                        .padding(.horizontal, 4)
                    } else if versions == nil {
                        Text("Loading older versions…")
                            .font(.footnote)
                            .foregroundColor(Color("TextSecondary"))
                            .padding(.horizontal, 4)
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle(summary.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.fraction(0.6), .large])
        .presentationDragIndicator(.visible)
        .task { await load() }
    }

    private func row(_ info: ArtifactV2VersionInfo?, isLatest: Bool) -> some View {
        let when = (info?.createdAt ?? summary.updatedAt)
        let relative = ArtifactV2Dates.parse(when)?.formatted(.relative(presentation: .named))
        let line = [info.map(author), relative].compactMap { $0 }.joined(separator: " · ")
        return Button { onPick(isLatest ? nil : info?.version) } label: {
            HStack(spacing: 11) {
                Group {
                    if isLatest {
                        ArtifactCardPreview(summary: summary)
                    } else {
                        Image(ArtifactV2Kind.iconAsset(for: summary.kind)).resizable().frame(width: 22, height: 22).opacity(0.75)
                    }
                }
                .frame(width: 40, height: 48)
                .background(Color("BgPanel"))
                .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                VStack(alignment: .leading, spacing: 2) {
                    Text(isLatest ? "Latest" : "Version \(info?.version ?? 0)")
                        .font(.subheadline.weight(.semibold))
                        .foregroundColor(Color("TextPrimary"))
                    if !line.isEmpty {
                        Text(line).font(.caption).foregroundColor(Color("TextSecondary")).lineLimit(1)
                    }
                    if let note = info?.note {
                        Text(note).font(.caption).foregroundColor(Color("TextPrimary")).multilineTextAlignment(.leading)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").font(.caption).foregroundColor(Color("TextTertiary"))
            }
            .padding(8)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
    }

    private func author(_ info: ArtifactV2VersionInfo) -> String {
        if let bot = info.botName { return bot }
        if info.authorId == "assistant" { return "Gizzi" }
        return info.authorId == AuthManager.shared.currentUserId ? "You" : "A collaborator"
    }

    private func load() async {
        failed = false
        do {
            versions = try await ArtifactsV2Client.shared.versions(id: summary.id)
        } catch is CancellationError {
        } catch where Task.isCancelled {
        } catch {
            failed = true
        }
    }
}
