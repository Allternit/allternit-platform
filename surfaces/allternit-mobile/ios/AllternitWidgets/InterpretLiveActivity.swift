import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

/// Lock Screen banner and Dynamic Island for a live Interpret session, driven
/// by `InterpretActivityManager` in the app. Tapping opens `allternit://interpret`.
struct InterpretLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: InterpretActivityAttributes.self) { context in
            InterpretLockScreenView(context: context)
                .activityBackgroundTint(Color("BgPanel"))
                .activitySystemActionForegroundColor(Color("TextPrimary"))
                .widgetURL(URL(string: "allternit://interpret"))
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    Label(context.attributes.pairLabel, systemImage: context.state.glyph)
                        .font(.subheadline.weight(.semibold))
                        .foregroundColor(.white)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Text(timerInterval: context.state.startedAt...Date.distantFuture, countsDown: false)
                        .font(.system(.callout, design: .rounded).monospacedDigit())
                        .foregroundColor(.white)
                        .frame(maxWidth: 70, alignment: .trailing)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    InterpretButtons(state: context.state, onDark: true)
                }
            } compactLeading: {
                Image(systemName: context.state.glyph).foregroundColor(.white)
            } compactTrailing: {
                Text(context.attributes.pairLabel)
                    .font(.caption2.weight(.semibold))
                    .foregroundColor(.white)
            } minimal: {
                Image(systemName: context.state.glyph).foregroundColor(.white)
            }
            .widgetURL(URL(string: "allternit://interpret"))
        }
        .smallActivityFamilyIfAvailable()
    }
}

private struct InterpretButtons: View {
    let state: InterpretActivityAttributes.ContentState
    let onDark: Bool

    var body: some View {
        if state.isEnded {
            Text("Session ended")
                .font(.caption)
                .foregroundColor(onDark ? .white.opacity(0.75) : .secondary)
        } else {
            HStack(spacing: 10) {
                Button(intent: InterpretToggleTalkIntent()) {
                    Label(state.isPaused ? "Talk" : "Pause", systemImage: state.isPaused ? "mic.fill" : "pause.fill")
                        .font(.footnote.weight(.semibold))
                        .frame(maxWidth: .infinity)
                }
                Button(intent: InterpretStopIntent()) {
                    Label("Stop", systemImage: "stop.fill")
                        .font(.footnote.weight(.semibold))
                        .frame(maxWidth: .infinity)
                }
            }
            .buttonStyle(.bordered)
            .tint(onDark ? .white : .accentColor)
        }
    }
}

private struct InterpretLockScreenView: View {
    let context: ActivityViewContext<InterpretActivityAttributes>

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Image(systemName: context.state.glyph)
                VStack(alignment: .leading, spacing: 2) {
                    Text(context.attributes.pairLabel).font(.headline)
                    Text(context.state.headsetConnected ? "\(context.state.label), headset" : context.state.label)
                        .font(.caption)
                        .foregroundColor(.secondary)
                }
                Spacer(minLength: 0)
                if !context.state.isEnded {
                    Text(timerInterval: context.state.startedAt...Date.distantFuture, countsDown: false)
                        .font(.system(.title3, design: .rounded).monospacedDigit())
                        .frame(maxWidth: 80, alignment: .trailing)
                }
            }
            InterpretButtons(state: context.state, onDark: false)
        }
        .padding(14)
    }
}
