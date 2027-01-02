#!/usr/bin/env python3
"""Generate Speech catalog bindings. No SDK install, build or model download.

Run with --ai ../allternit-ai; --check checks mirrors without writing.
Swift is embedded in the existing VoiceRouter source to preserve Xcode membership.
"""
import argparse
import hashlib
import json
import re
from pathlib import Path

SHA256 = re.compile(r'[0-9a-f]{64}')
ROOT = Path(__file__).resolve().parents[1]
BEGIN = '// BEGIN GENERATED SPEECH CATALOG'
END = '// END GENERATED SPEECH CATALOG'


def base_code(code):
    return re.split('[-_]', code)[0]


def check_tinyasr(asr):
    """Refuse a table that would send a language to a pack without it."""
    packs = {p['id']: p for p in asr['packs']}
    assert len(packs) == len(asr['packs']) and 'base' not in packs
    assert asr['encoding'] == 'gzip'
    assert asr['assetBase'] == 'tinyasr/' + asr['modelRevision'][:8]
    assert asr['modelRevision'] in asr['upstreamBase']
    files = [*asr['base'], asr['tinylid'], *asr['packs']]
    assert len({f['file'] for f in files}) == len(files)
    for f in files:
        assert SHA256.fullmatch(f['sha256']) and f['bytes'] > 0, f['file']
        assert not f['file'].endswith('.gz'), f['file']
    table = asr['languagePack']
    for code, pack in table.items():
        languages = packs[pack]['languages']
        assert code in languages or code in map(base_code, languages), code
    codes = {code for p in packs.values() for code in p['languages']}
    for code in codes:
        assert code in table or base_code(code) in table, code
    for tag, code in asr['languageAliases'].items():
        pack = table.get(code) or table[base_code(code)]
        assert code in packs[pack]['languages'], tag


def check_omnilingual(omni, asr):
    """It fills TinyASR's gaps on Desktop; it never competes for a language."""
    assert omni['file'].endswith('.tar.bz2') and omni['upstream'].endswith('/' + omni['file'])
    assert SHA256.fullmatch(omni['sha256']) and omni['bytes'] > 0
    assert omni['languages'] and not set(omni['languages']) & set(asr['languagePack'])
    assert omni['early'] is True and omni['surfaces'] == ['desktop']


def literal(value):
    # Swift does not read JSON's \uXXXX escapes, so write the characters.
    return json.dumps(value, ensure_ascii=False)


def swift_tinyasr(asr):
    def file(f):
        return f'ModelFile(file: {literal(f["file"])}, bytes: {f["bytes"]}, sha256: {literal(f["sha256"])})'

    def table(name, values):
        rows = ',\n'.join(f'            {literal(k)}: {literal(v)}' for k, v in values.items())
        return f'        static let {name}: [String: String] = [\n{rows}\n        ]\n'

    out = '    /// Sizes and hashes are of the gzip files; `file` is the unpacked name.\n'
    out += '    enum TinyAsr {\n'
    out += '        struct ModelFile: Sendable {\n'
    out += '            let file: String\n            let bytes: Int64\n            let sha256: String\n'
    out += '            var asset: String { "\\(assetBase)/\\(file).gz" }\n'
    out += '            var upstream: String { "\\(upstreamBase)/\\(file).gz" }\n        }\n'
    out += '        struct Pack: Sendable {\n'
    out += '            let id: String\n            let model: ModelFile\n'
    out += '            let languages: [String]\n            let eou: Bool\n        }\n'
    out += f'        static let assetBase = {literal(asr["assetBase"])}\n'
    out += f'        static let upstreamBase = {literal(asr["upstreamBase"])}\n'
    out += '        static let base: [ModelFile] = [\n'
    out += ',\n'.join(f'            {file(f)}' for f in asr['base']) + '\n        ]\n'
    out += f'        static let tinylid = {file(asr["tinylid"])}\n'
    out += f'        static let tinylidMinProbability: Float = {asr["tinylid"]["minProbability"]}\n'
    out += '        static let packs: [Pack] = [\n'
    out += ',\n'.join(
        f'            Pack(id: {literal(p["id"])}, model: {file(p)}, '
        f'languages: {literal(p["languages"])}, eou: {literal(p["eou"])})' for p in asr['packs'])
    out += '\n        ]\n'
    out += table('languagePack', asr['languagePack'])
    out += table('languageAliases', asr['languageAliases'])
    return out + '    }\n'


def kotlin_tinyasr(asr):
    def file(f):
        return f'ModelFile({literal(f["file"])}, {f["bytes"]}L, {literal(f["sha256"])})'

    def table(name, values):
        rows = ',\n'.join(f'            {literal(k)} to {literal(v)}' for k, v in values.items())
        return f'        val {name} = mapOf(\n{rows}\n        )\n'

    out = '    /** Sizes and hashes are of the gzip files; `file` is the unpacked name. */\n'
    out += '    object TinyAsr {\n'
    out += '        class ModelFile(val file: String, val bytes: Long, val sha256: String) {\n'
    out += '            val asset: String get() = "$ASSET_BASE/$file.gz"\n'
    out += '            val upstream: String get() = "$UPSTREAM_BASE/$file.gz"\n        }\n'
    out += '        class Pack(val id: String, val model: ModelFile, val languages: List<String>, val eou: Boolean)\n'
    out += f'        const val ASSET_BASE = {literal(asr["assetBase"])}\n'
    out += f'        const val UPSTREAM_BASE = {literal(asr["upstreamBase"])}\n'
    out += '        val base = listOf(\n'
    out += ',\n'.join(f'            {file(f)}' for f in asr['base']) + '\n        )\n'
    out += f'        val tinylid = {file(asr["tinylid"])}\n'
    out += f'        const val TINYLID_MIN_PROBABILITY = {asr["tinylid"]["minProbability"]}f\n'
    out += '        val packs = listOf(\n'
    out += ',\n'.join(
        f'            Pack({literal(p["id"])}, {file(p)}, '
        f'listOf({", ".join(literal(l) for l in p["languages"])}), {literal(p["eou"])})' for p in asr['packs'])
    out += '\n        )\n'
    out += table('languagePack', asr['languagePack'])
    out += table('languageAliases', asr['languageAliases'])
    return out + '    }\n'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--ai', type=Path, required=True)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    raw = (ROOT / 'contracts/speech/catalog.json').read_bytes()
    catalog = json.loads(raw)
    assert catalog['version'] == 1 and catalog['name'] == 'Speech'
    ids = [p['id'] for p in catalog['providers']]
    assert len(ids) == len(set(ids))
    assert set(catalog['defaultManagedRoutes']) == set(catalog['managedLanguages'])
    assert set(catalog['defaultManagedRoutes'].values()) <= set(ids)
    check_tinyasr(catalog['localStt']['tinyasr'])
    check_omnilingual(catalog['localStt']['omnilingual'], catalog['localStt']['tinyasr'])
    digest = hashlib.sha256(raw).hexdigest()
    header = f'// Generated by scripts/sync-speech.py; catalog sha256 {digest}\n'
    ts = header + 'export const SPEECH = ' + json.dumps(catalog, indent=2, ensure_ascii=False) + ' as const;\n'
    ts += '''export type SpeechMode = typeof SPEECH.modes[number]['id'];
export type SpeechProviderId = typeof SPEECH.providers[number]['id'];
export const speechModeLabel = (id: SpeechMode): string =>
  SPEECH.modes.find(mode => mode.id === id)!.label;
export const localSpeechModel = (profile: keyof typeof SPEECH.localSttSelections): string =>
  SPEECH.localSttSelections[profile];
'''
    outputs = {
        args.ai.resolve() / 'src/lib/speech/catalog.ts': ts,
        ROOT / 'cmd/gizzi-code/src/runtime/speech/catalog.ts': ts,
        ROOT / 'surfaces/platform.allternit.com/src/lib/speech/catalog.ts': ts,
    }
    swift = header + 'enum SpeechCatalog {\n    static let name = "Speech"\n'
    swift += '    static let modes: [String: String] = [\n'
    swift += ',\n'.join(f'        {json.dumps(m["id"])}: {json.dumps(m["label"])}' for m in catalog['modes'])
    swift += '\n    ]\n    static let conversationRoutes: [String: [String]] = [\n'
    swift += ',\n'.join(f'        {json.dumps(k)}: {json.dumps(v)}' for k, v in catalog['conversationRoutes'].items())
    swift += '\n    ]\n' + swift_tinyasr(catalog['localStt']['tinyasr']) + '}\n'
    swift_path = ROOT / 'surfaces/allternit-mobile/ios/Core/Voice/VoiceRouter.swift'
    text = swift_path.read_text(encoding='utf-8')
    if BEGIN in text:
        before, rest = text.split(BEGIN, 1)
        _, after = rest.split(END, 1)
        text = before + BEGIN + '\n' + swift + END + after
    else:
        text = text.rstrip() + '\n\n' + BEGIN + '\n' + swift + END + '\n'
    outputs[swift_path] = text
    kotlin = header + 'package com.allternit.feature.chat.voice\n\nobject SpeechCatalog {\n    const val name = "Speech"\n'
    kotlin += '    val modes = mapOf(\n'
    kotlin += ',\n'.join(f'        {json.dumps(m["id"])} to {json.dumps(m["label"])}' for m in catalog['modes'])
    kotlin += '\n    )\n    val conversationRoutes = mapOf(\n'
    kotlin += ',\n'.join(f'        {json.dumps(k)} to listOf({", ".join(json.dumps(v) for v in values)})' for k, values in catalog['conversationRoutes'].items())
    kotlin += '\n    )\n' + kotlin_tinyasr(catalog['localStt']['tinyasr']) + '}\n'
    outputs[ROOT / 'surfaces/allternit-mobile/android/feature/chat/src/main/java/com/allternit/feature/chat/voice/SpeechCatalog.kt'] = kotlin
    stale = []
    for path, text in outputs.items():
        if path.exists() and path.read_text(encoding='utf-8') == text:
            continue
        if args.check:
            stale.append(str(path))
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding='utf-8')
    if stale:
        raise SystemExit('Stale Speech bindings:\n' + '\n'.join(stale))
    print(f'Speech catalog: {len(outputs)} bindings ' + ('current' if args.check else 'synchronized'))


if __name__ == '__main__':
    main()
