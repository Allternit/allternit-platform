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

/// STEP I1b CONNECTS HERE. The run view's Review button opens this screen and
/// nothing else in the app does. I1b replaces the body with the full review:
/// every recipient and text, then Approve or Reject (contract section 6).
/// Until then it says where to answer; it can't approve anything.
struct AutomationReviewScreen: View {
    let request: AutomationReviewRequest

    var body: some View {
        ScrollView {
            FriendlyStateView(
                icon: "hand.raised",
                title: "Answer this on your computer",
                message: "\(request.message) Open Allternit on your computer to read all of it before you answer."
            )
        }
        .navigationTitle("Review")
        .navigationBarTitleDisplayMode(.inline)
        .background(Color("BgPrimary"))
    }
}
