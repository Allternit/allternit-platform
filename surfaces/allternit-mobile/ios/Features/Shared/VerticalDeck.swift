import SwiftUI

/// Deck as a vertical scroll of large, full-width cards (never a sideways
/// pager). Place it inside the page's own ScrollView; the cards load lazily.
/// Same idea as the session overview's wrapped deck, for views whose cards
/// are content-sized rather than fixed-size.
struct VerticalDeck<ID: Hashable, Card: View>: View {
    let ids: [ID]
    var spacing: CGFloat = 18
    @ViewBuilder var card: (ID) -> Card

    var body: some View {
        LazyVStack(alignment: .leading, spacing: spacing) {
            ForEach(ids, id: \.self) { id in
                card(id)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}
