import SwiftUI

/// What a run is asking the person for.
struct AutomationReviewRequest: Identifiable, Hashable {
    let runId: String
    let stepId: String
    /// `needsYou.reason`: `approval`, `question` or `result_unknown`.
    let reason: String
    let approvalId: String?
    let message: String
    var id: String { "\(runId)/\(stepId)" }
}

/// What the Review button of a run opens: the full review of an approval, or a
/// question with its answers.
struct AutomationReviewScreen: View {
    @ObservedObject var store: AutomationItemsStore
    let request: AutomationReviewRequest
    let done: () -> Void

    var body: some View {
        if request.reason != "approval" {
            AutomationQuestionView(store: store, request: request, done: done)
        } else if let id = request.approvalId {
            AutomationApprovalView(approvalId: id, done: done)
        } else {
            ScrollView {
                FriendlyStateView(icon: "hand.raised", title: "Couldn't find what this asks",
                                  message: "Go back and pull down to load the run again.")
            }
            .navigationTitle("Review")
            .navigationBarTitleDisplayMode(.inline)
            .background(Color("BgPrimary"))
        }
    }
}
