import SwiftUI

/// The Look sheet (allternit-ai BotLookSheet.tsx, Shell IA M4), opened from "Look" in
/// the bot's ⋯ menu: a background colour block and all 22 looks in three groups. Every
/// choice shows live on the bot's own screen behind the sheet (a draft); Save keeps it
/// for this bot and syncs it through the bot profile, Cancel puts the screen back.
struct BotLookSheet: View {
    let bot: AgentRecord
    let accent: String?

    @ObservedObject private var looks = BotLookStore.shared
    @ObservedObject private var backdrops = StageBackdropStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var variant = "plain"
    @State private var color: String?
    @State private var custom = Color.gray
    @State private var busy = false
    @State private var seeded = false
    /// The last Save came back without the server keeping `stage`: the look is on this device only.
    @State private var savedDeviceOnly = false

    private let columns = Array(repeating: GridItem(.flexible(), spacing: 8), count: 4)
    // 11 colours + the custom-colour well = 12 cells: two full rows of 6, no lonely last row.
    private let swatchColumns = Array(repeating: GridItem(.flexible(), spacing: 0), count: 6)

    /// Same meaning as the web toast: this bot's look lives on this device because the profile
    /// does not carry `stage` (older server). Shown while that is the case, and right after a Save.
    private var deviceOnly: Bool {
        #if DEBUG
        if UserDefaults.standard.string(forKey: "bot-look-device-only") != nil { return true }
        #endif
        return savedDeviceOnly || (bot.botProfile?.stage?.variant == nil && looks.hasDeviceLook(botId: bot.id))
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if deviceOnly { deviceNotice }
                    colourBlock
                    ForEach(BotLookGroups.groups, id: \.label) { group in
                        VStack(alignment: .leading, spacing: 8) {
                            Text(group.label.uppercased())
                                .font(.system(size: 11, weight: .semibold))
                                .tracking(0.5)
                                .foregroundColor(Color("TextTertiary"))
                            LazyVGrid(columns: columns, spacing: 10) {
                                ForEach(group.ids, id: \.self) { tile($0) }
                            }
                        }
                    }
                    Button("Reset to Settings") { Task { await commit(reset: true) } }
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(minHeight: 44)
                        .disabled(busy)
                }
                .padding(16)
            }
            .navigationTitle("Look")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { Task { await commit(reset: false) } }.disabled(busy)
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .presentationBackgroundInteraction(.enabled(upThrough: .medium))
        .onAppear {
            guard !seeded else { return }
            seeded = true
            let start = looks.resolve(bot: bot, backdrops: backdrops)
            variant = start.variant
            color = start.color
            if let c = start.color { custom = Color(hex: c) }
        }
        .onChange(of: variant) { _, _ in publish() }
        .onChange(of: color) { _, _ in publish() }
        // Cancel, swipe-down and Save all end here: the draft never outlives the sheet.
        .onDisappear { looks.clearDraft(botId: bot.id) }
    }

    private func publish() {
        guard seeded else { return }
        looks.setDraft(BotLook(variant: variant, color: color), botId: bot.id)
    }

    private func commit(reset: Bool) async {
        busy = true
        // `.deviceOnly` (an older server that drops `stage`) still keeps the look on this device.
        let result = await looks.save(bot: bot, look: reset ? nil : BotLook(variant: variant, color: color))
        busy = false
        if result == .deviceOnly && !reset {
            // Say where it was kept before the sheet goes.
            savedDeviceOnly = true
            try? await Task.sleep(nanoseconds: 1_600_000_000)
        }
        dismiss()
    }

    // MARK: Colour block

    private var colourBlock: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Background colour").font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            LazyVGrid(columns: swatchColumns, spacing: 0) {
                ForEach(BotLookGroups.colours, id: \.name) { item in
                    let on = (color?.lowercased()) == item.hex?.lowercased()
                    Button { color = item.hex; if let h = item.hex { custom = Color(hex: h) } } label: {
                        Circle()
                            .fill(item.hex.map { Color(hex: $0) } ?? Color("BgPrimary"))
                            .frame(width: 28, height: 28)
                            // Strong ring: dark swatches on the dark card (and white on white) stay visible.
                            .overlay(Circle().strokeBorder(Color("BorderStrong"), lineWidth: 1.5))
                            .overlay(Circle().stroke(Color("TextPrimary"), lineWidth: on ? 2 : 0).padding(-3))
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(item.name)
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
                // The twelfth cell: any colour, in the same circle size.
                ColorPicker("Pick any colour", selection: $custom, supportsOpacity: false)
                    .labelsHidden()
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .accessibilityLabel("Pick any colour")
                    .onChange(of: custom) { _, value in
                        let hex = BotAccentPalette.hex(value)
                        if hex != color?.lowercased() { color = hex }
                    }
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("FillNeutral")))
    }

    private var deviceNotice: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "iphone").font(.system(size: 13, weight: .medium)).padding(.top, 1)
            Text("Saved on this device only. It syncs once the server keeps looks.")
                .font(.system(size: 13))
                .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundColor(Color("TextSecondary"))
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
        .accessibilityElement(children: .combine)
    }

    // MARK: Look tiles

    private func tile(_ id: String) -> some View {
        let on = variant == id
        let base = color.map { Color(hex: $0) }
        return Button { variant = id } label: {
            VStack(alignment: .leading, spacing: 4) {
                StageBackdropView(variant: id, colors: [accent], size: .tile, still: true, veil: false,
                                  veilColor: base ?? Color("BgPrimary"))
                    .aspectRatio(4 / 3, contentMode: .fit)
                    .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .stroke(on ? Color("TextPrimary") : Color("BorderSubtle"), lineWidth: on ? 2 : 1))
                    .overlay(alignment: .topTrailing) {
                        if on {
                            Image(systemName: "checkmark")
                                .font(.system(size: 8, weight: .bold))
                                .foregroundColor(Color("BgPrimary"))
                                .frame(width: 16, height: 16)
                                .background(Circle().fill(Color("TextPrimary")))
                                .padding(4)
                        }
                    }
                Text(StageBackdrops.name(id))
                    .font(.system(size: 10.5, weight: on ? .semibold : .regular))
                    .foregroundColor(on ? Color("TextPrimary") : Color("TextSecondary"))
                    .lineLimit(1)
            }
        }
        .buttonStyle(.plain)
        .accessibilityLabel(StageBackdrops.name(id))
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}
