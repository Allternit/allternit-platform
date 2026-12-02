import SwiftUI

/// The detail card for a bot template (Desktop TemplateGallery's selected
/// card): big avatar, name, tagline, what it does, its routines, example
/// prompts and the one primary action, Use template. Everything shown comes
/// from the template itself; nothing is invented.
struct BotTemplateDetailView: View {
    let template: GalleryBotTemplate
    let noComputer: Bool
    let onUse: () -> Void

    @Environment(\.dismiss) private var dismiss

    private var bundled: MeetBotTemplate? {
        if case .bundled(let t) = template { return t }
        return nil
    }
    private var tint: Color { bundled?.accent ?? Color("TextSecondary") }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    hero
                    if let about = aboutText {
                        section("What it does") {
                            Text(about)
                                .font(.system(size: 15))
                                .foregroundColor(Color("TextPrimary"))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    if let t = bundled, !t.visibleRoutines.isEmpty {
                        section("Routines") {
                            ForEach(t.visibleRoutines, id: \.id) { r in
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(r.title)
                                        .font(.system(size: 14, weight: .medium))
                                        .foregroundColor(Color("TextPrimary"))
                                    if let when = r.scheduleLabel {
                                        Text(when)
                                            .font(.system(size: 12))
                                            .foregroundColor(Color("TextSecondary"))
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(12)
                                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
                                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
                            }
                        }
                    }
                    if let t = bundled {
                        let prompts = ([t.firstTask.prompt] + t.starterPrompts).filter { !$0.isEmpty }
                        if !prompts.isEmpty {
                            section("Try asking") {
                                ForEach(prompts, id: \.self) { p in
                                    Text(p)
                                        .font(.system(size: 14))
                                        .foregroundColor(Color("TextSecondary"))
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                        .padding(12)
                                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                                }
                            }
                        }
                    }
                    if noComputer {
                        NeedsComputerLine(text: "It runs once a computer connects", style: .card)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 8)
                .padding(.bottom, 24)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .safeAreaInset(edge: .bottom) {
                Button {
                    Haptics.light()
                    onUse()
                } label: {
                    Text(noComputer ? "Save to my account" : "Use template")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundColor(Color("BgPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 50)
                        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("TextPrimary")))
                }
                .buttonStyle(.plain)
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .background(Color("BgPrimary"))
            }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    GlassCircleButton(systemImage: "xmark", label: "Close", size: 34) { dismiss() }
                }
            }
        }
        .presentationDetents([.large])
    }

    private var aboutText: String? {
        if let welcome = bundled?.welcome, !welcome.isEmpty { return welcome }
        let line = template.line.trimmingCharacters(in: .whitespacesAndNewlines)
        return line.isEmpty ? nil : line
    }

    private var hero: some View {
        VStack(spacing: 10) {
            Text(String(template.name.prefix(1)).uppercased())
                .font(.system(size: 34, weight: .semibold))
                .foregroundColor(.white)
                .frame(width: 88, height: 88)
                .background(RoundedRectangle(cornerRadius: 24, style: .continuous).fill(tint))
                .accessibilityHidden(true)
            Text(template.name)
                .font(.system(size: 22, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .multilineTextAlignment(.center)
            Text(template.line)
                .font(.system(size: 14))
                .foregroundColor(Color("TextSecondary"))
                .multilineTextAlignment(.center)
            if !template.category.isEmpty {
                Text(template.category.capitalized)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.horizontal, 9).padding(.vertical, 3)
                    .background(Capsule().fill(Color("FillNeutral")))
            }
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .combine)
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title)
                .font(.system(size: 13))
                .foregroundColor(Color("TextTertiary"))
            content()
        }
    }
}
