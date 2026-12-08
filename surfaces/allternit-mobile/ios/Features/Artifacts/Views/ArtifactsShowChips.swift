import SwiftUI

/// "Show" chips on the Artifacts page: Everything, Apps, Plans, Pages, Shared
/// (web src/views/library/parts/ShowChips.tsx; look R2-C-phone.png).
/// One radio-style group; replaces the owner part of the filter popover.
enum ArtifactShowChip: String, CaseIterable, Identifiable {
    case all, apps, plans, pages, shared

    var id: String { rawValue }

    var label: String {
        switch self {
        case .all: return "Everything"
        case .apps: return "Apps"
        case .plans: return "Plans"
        case .pages: return "Pages"
        case .shared: return "Shared"
        }
    }
}

struct ArtifactsShowChips: View {
    @Binding var value: ArtifactShowChip
    var onChange: (ArtifactShowChip) -> Void = { _ in }

    var body: some View {
        GlassCategoryPicker(title: "Show artifacts", categories: ArtifactShowChip.allCases.map {
            GlassCategory(id: $0.rawValue, label: $0.label, symbol: symbol($0))
        }, selection: Binding(get: { value.rawValue }, set: { id in
            guard let next = ArtifactShowChip(rawValue: id), next != value else { return }
            value = next
            onChange(next)
        }))
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func symbol(_ chip: ArtifactShowChip) -> String {
        switch chip {
        case .all: return "square.grid.2x2"
        case .apps: return "app"
        case .plans: return "checklist"
        case .pages: return "doc.text"
        case .shared: return "person.2"
        }
    }
}
