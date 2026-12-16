import AppKit
import SwiftUI

/// Hosting view that accepts the initial mouse-down even on a non-activating panel so a single
/// click inside the flyout triggers paste immediately without first focusing the window.
final class FirstMouseHostingView<Content: View>: NSHostingView<Content> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool {
        true
    }
}

/// Non-activating side flyout window that displays the clips of an active Fold Group or the
/// snippets of an active Snippet Group beside the main floating panel.
@MainActor
final class GroupFlyoutController {
    static let width: CGFloat = 368
    static let verticalPadding: CGFloat = FoldclipTheme.Spacing.xs

    static func preferredSize(itemCount: Int) -> CGSize {
        let count = max(itemCount, 1)
        let height = verticalPadding * 2
            + CGFloat(count) * PanelRowView.rowHeight
            + CGFloat(max(count - 1, 0)) * PanelRowView.rowSpacing
        return CGSize(width: width, height: height)
    }

    private(set) var isShown = false
    private(set) var currentPlacement: FlyoutPlacement?

    private var panel: NonKeyPanel?

    var panelFrame: CGRect? {
        panel?.frame
    }

    func show(placement: FlyoutPlacement, controller: FloatingPanelController) {
        let panel = ensurePanel(controller: controller)
        currentPlacement = placement
        panel.setFrame(placement.frame, display: true)
        if !isShown {
            panel.alphaValue = 1
            panel.orderFrontRegardless()
            isShown = true
        }
    }

    func updatePosition(_ placement: FlyoutPlacement) {
        guard isShown, let panel else { return }
        currentPlacement = placement
        if panel.frame != placement.frame {
            panel.setFrame(placement.frame, display: true)
        }
    }

    func dismiss() {
        guard isShown else { return }
        panel?.orderOut(nil)
        isShown = false
        currentPlacement = nil
    }

    private func ensurePanel(controller: FloatingPanelController) -> NonKeyPanel {
        if let panel { return panel }
        let panel = NonKeyPanel(contentRect: NSRect(origin: .zero, size: CGSize(width: Self.width, height: 120)))
        let hosting = FirstMouseHostingView(rootView: GroupFlyoutView(controller: controller))
        hosting.frame = NSRect(origin: .zero, size: CGSize(width: Self.width, height: 120))
        configureRoundedPanelLayer(hosting)
        panel.contentView = hosting
        self.panel = panel
        return panel
    }
}

private struct GroupFlyoutView: View {
    let controller: FloatingPanelController

    private var state: PanelNavigationState { controller.state }
    private var store: FoldclipStore { controller.dependencies.store }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: PanelRowView.rowSpacing) {
                    let rows = state.flyoutRows
                    ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                        let isSelected = state.focusTarget == .flyout && index == state.flyoutSelectedIndex
                        PanelRowView(
                            row: row,
                            isSelected: isSelected,
                            query: "",
                            state: state,
                            store: store
                        )
                        .onTapGesture {
                            controller.clickFlyout(index: index)
                        }
                        .onHover { hovering in
                            controller.hoverFlyout(index: index, isHovering: hovering)
                        }
                    }
                }
                .padding(.vertical, GroupFlyoutController.verticalPadding)
            }
            .onChange(of: state.flyoutScrollRequestID) { _, _ in
                let rows = state.flyoutRows
                let index = state.flyoutSelectedIndex
                guard rows.indices.contains(index) else { return }
                proxy.scrollTo(rows[index].id, anchor: .center)
            }
            .onChange(of: state.activeFlyoutGroup) { _, _ in
                guard let firstID = state.flyoutRows.first?.id else { return }
                proxy.scrollTo(firstID, anchor: .top)
            }
        }
        .frame(width: GroupFlyoutController.width)
        .floatingPanelSurface()
        .onHover { hovering in
            controller.setPointerInsideFlyout(hovering)
        }
    }
}
