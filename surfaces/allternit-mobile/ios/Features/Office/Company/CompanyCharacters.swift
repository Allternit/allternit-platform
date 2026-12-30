import Foundation

/// The characters a bot of your own can look like: the web's avatar packs
/// (allternit-ai create-bot/avatar-packs.ts), in the order its picker shows them.
/// Office saves one as `pack/character`.
struct CompanyCharacterPack: Identifiable, Sendable {
    struct Character: Identifiable, Sendable {
        /// `originals/pip`, as it is saved.
        let id: String
        let name: String
        fileprivate let file: String
    }

    let id: String, name: String
    let characters: [Character]

    /// `list`: `id:Name`, with the ending of its picture when that is not webp.
    private init(_ id: String, _ name: String, _ list: String) {
        self.id = id
        self.name = name
        characters = list.split(separator: ",").compactMap { item in
            let parts = item.split(separator: ":", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            guard parts.count == 2 else { return nil }
            let file = parts[0].split(separator: ".").map(String.init)
            return Character(id: "\(id)/\(file[0])", name: parts[1], file: "/avatar-packs/\(id)/\(file[0]).\(file.count > 1 ? file[1] : "webp")")
        }
    }

    /// Where a character's still picture is. Nil for one that is in no pack here.
    static func portrait(_ art: String) -> String? { files[art] }
    private static let files = Dictionary(all.flatMap(\.characters).map { ($0.id, $0.file) }, uniquingKeysWith: { a, _ in a })

    static let all: [CompanyCharacterPack] = [
        .init("originals", "Originals", """
            pip:Pip, pip-gray:Gray Pip, ova:Ova, cubo:Cubo, lozen:Lozen, tri:Tri, drip:Drip, nimbo:Nimbo, hex:Hex, penta:Penta,
            dia:Dia, trapp:Trapp, beano:Beano, lovo:Lovo, clove:Clove, bloom:Bloom, twinkle:Twinkle
            """),
        .init("minimals", "Minimals", """
            mark-alpha:Mark Alpha, mark-beta:Mark Beta, mark-gamma:Mark Gamma, mark-delta:Mark Delta, mark-sigma:Mark Sigma,
            mark-omega:Mark Omega, mark-kappa:Mark Kappa, mark-lambda:Mark Lambda
            """),
        .init("gizzi-family", "Gizzi Family", """
            gizzi:Gizzi, gizzi-bright:Gizzi Bright, gizzi-calm:Gizzi Calm, gizzi-bold:Gizzi Bold, gizzi-dreamy:Gizzi Dreamy,
            gizzi-grit:Gizzi Grit, gizzi-jolt:Gizzi Jolt, gizzi-sage:Gizzi Sage
            """),
        .init("gizzi-youtube", "Gizzi YouTube", """
            gizzi.png:Gizzi, drop.png:Dropsy, moon.png:Sister Crescent, rimraf.svg:Rimraf, yessir.svg:Yessir,
            modem.svg:Brother Modem, spicy.svg:The Spicy One, gem.svg:Gem, ini.svg:Ini, goldie.svg:Goldie, acolyte.svg:Acolyte,
            host.svg:The Host
            """),
        .init("gizzi-brawl", "Gizzi Brawl", """
            clawd:Clawd, opencode:OpenCode, kimi:Kimi, qwen:Qwen, deepseek:DeepSeek, gemini:Gemini, openclaw:OpenClaw, hermes:Hermes,
            husk:Husk, nemotron:Nemotron, muse:Muse, glm:GLM, ollama:Ollama, omp:OMP, codex:Codex, grok:Grok,
            gizzi-super:Super Gizzi, clawd-super:Clawd Constitution, openclaw-super:OpenClaw Molt, opencode-super:OpenCode Fork,
            ollama-super:Ollama Local, hermes-super:Hermes Messenger, nemotron-super:Nemotron CUDA, muse-super:Muse Wonder,
            qwen-super:Qwen Tongyi, deepseek-super:DeepSeek R1, gemini-super:Gemini Ultra, kimi-super:Kimi Moonshot,
            glm-super:GLM Z-Burst, husk-super:Husk Colony, omp-super:OMP Irrational, codex-super:Super Codex, grok-super:Super Grok,
            gizzi-lightning:Gizzi Lightning
            """),
        .init("clawd-crew", "Clawd Crew", """
            clawd.svg:Clawd, pinch.svg:Pinch, scuttle.svg:Scuttle, tidepool.svg:Tidepool, molt.svg:Molt, barnacle.svg:Barnacle,
            shelly.svg:Shelly, inky.svg:Inky
            """),
        .init("duet-carry", "Duet Carry", """
            coda.svg:Coda, lyra.svg:Lyra, trill.svg:Trill, hum.svg:Hum, riff.svg:Riff, echo.svg:Echo, tempo.svg:Tempo,
            cadence.svg:Cadence
            """),
        .init("grok-carry", "Grok Carry", """
            pip-gray:Gray Pip, orbik:Orbik, lumen:Lumen, flare:Flare, muse:Muse, prism:Prism, quark:Quark, rogue:Rogue, zest:Zest
            """),
        .init("codex-carry", "Codex Carry", """
            nib:Nib, pico:Pico, wisp:Wisp, mochi:Mochi, bean:Bean, tumble:Tumble, pip:Pip, sprocket:Sprocket
            """),
        .init("alloy-classic", "Alloy Classic", """
            atlas:Atlas, bolt:Bolt, clank:Clank, dial:Dial, echo-unit:Echo, fable:Fable, gasket:Gasket, hertz:Hertz
            """),
        .init("alloy-pro", "Alloy Pro", """
            vantage:Vantage, caliber:Caliber, signal:Signal, monolith:Monolith, circuit:Circuit, drift:Drift, keystone:Keystone,
            vector:Vector
            """),
        .init("mecha", "Mecha", """
            riker:Riker, kaizen:Kaizen, blitz:Blitz, seraph:Seraph, titan-9:Titan-9, vanguard:Vanguard, yoroi:Yoroi, zerog:Zero-G
            """),
        .init("space-corps", "Space Corps", """
            commander:Commander, navigator:Navigator, engineer-pod:Pod Engineer, science-officer:Science Officer,
            drone-walker:Drone Walker, scavenger:Scavenger, pathfinder:Pathfinder, comet:Comet
            """),
        .init("retro-pixel", "Retro Pixel", """
            bitbuddy:BitBuddy, chips:Chips, pixel-pete:Pixel Pete, rolly:Rolly, glint:Glint, modem:Modem, sprite-8:Sprite-8, crt:CRT
            """),
        .init("cyber", "Cyber", """
            neon-district:Neon District, chrome-riot:Chrome Riot, ghostline:Ghostline, synth:Synth, wire:Wire, pulse:Pulse,
            glitch:Glitch, halo:Halo
            """),
        .init("creatures", "Creatures", """
            fern:Fern the Fox, milo:Milo the Cat, otis:Otis the Owl, axi:Axi the Axolotl, bramble:Bramble the Hedgehog,
            cleo:Cleo the Chameleon, dusty:Dusty the Moth, reeds:Reeds the Heron
            """),
        .init("dot-friends", "Dot Friends", """
            hop:Hop, pixel:Pixel, orbit:Orbit, servo:Servo, crumb:Crumb, sleuth:Sleuth, quill:Quill, nimbus:Nimbus, bleu:Bleu,
            lily:Lily, sunny:Sunny, rosie:Rosie
            """),
        .init("magic", "Magic", """
            wisp-lantern:Wisp Lantern, emberwhelp:Emberwhelp, moss-golem:Moss Golem, runefox:Runefox, tide-sprite:Tide Sprite,
            cinderling:Cinderling, gale-drift:Gale Drift, thistle-imp:Thistle Imp
            """),
        .init("nature", "Nature", """
            leafheart:Leafheart, stonefather:Stonefather, emberkin:Emberkin, riverstone:Riverstone, bloom:Bloom,
            fungal-king:Fungal King, windwalker:Windwalker, deep-root:Deep Root
            """),
        .init("orbs", "Orbs", """
            plasma:Plasma, ember:Ember, frost:Frost, void:Void, aurum:Aurum, tide:Tide, spore:Spore, volt:Volt
            """),
        .init("soft-vinyl", "Soft Vinyl", """
            nova:Nova, jun:Jun, ama:Ama, theo:Theo, rosa:Rosa, kai:Kai, dev:Dev, lumi:Lumi
            """),
        .init("office-professionals", "Office Professionals", """
            imani.png:Imani Cross, mara.png:Mara Venn, nia.png:Dr. Nia Rowan, theo.png:Theo Vale, maya.png:Maya Torres,
            kest.png:Senator Leah Kest, daniel.png:Daniel Ortiz, ray.png:Ray Okafor, saanvi.png:Dr. Saanvi Das, li-wei.png:Li Wei,
            amir.png:Amir, kira.png:Kira, grant.png:Grant, jonah.png:Jonah, elena.png:Elena
            """),
    ]
}
