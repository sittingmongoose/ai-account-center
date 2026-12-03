import SwiftUI
import CCSBarCore

struct CheckCircle: View {
  var draw = false
  var size: CGFloat = TrayMetrics.check
  @State private var progress: CGFloat = 1
  @Environment(\.trayStaticRender) private var staticRender
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    withPalette { palette in
      ZStack {
        Circle().fill(palette.accent)
        CheckShape().trim(from: 0, to: progress)
          .stroke(palette.accentInk, style: StrokeStyle(lineWidth: size * 0.105, lineCap: .round, lineJoin: .round))
      }
    }
    .frame(width: size, height: size)
    .onAppear {
      guard draw, !staticRender, !reduceMotion else { return }
      progress = 0
      withAnimation(.trayValue(duration: TrayMotion.checkDuration).delay(0.12)) { progress = 1 }
    }
  }
}

private struct CheckShape: Shape {
  func path(in rect: CGRect) -> Path {
    var path = Path()
    let s = rect.width / 20
    path.move(to: CGPoint(x: 6.4 * s, y: 10.3 * s))
    path.addLine(to: CGPoint(x: 8.9 * s, y: 12.8 * s))
    path.addLine(to: CGPoint(x: 13.7 * s, y: 7.8 * s))
    return path
  }
}

struct ActiveLabel: View {
  let platform: String
  var draw = false
  var probe = ""
  var body: some View {
    withPalette { palette in
      HStack(spacing: TrayMetrics.checkGap) {
        CheckCircle(draw: draw).alignmentProbe("\(probe)|icon")
        VStack(alignment: .leading, spacing: 0) {
          Text("Active").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(palette.label)
            .alignmentProbe("\(probe)|label")
          Text("on \(TrayFormat.platformName(platform))").font(.system(size: 11)).foregroundStyle(palette.label2)
            .alignmentProbe("\(probe)|sub")
        }
        .lineLimit(1)
      }
      .fixedSize()
      .accessibilityElement(children: .combine)
      .accessibilityLabel("Active on \(TrayFormat.platformName(platform))")
    }
  }
}

struct SlotButton: View {
  let title: String
  let help: String
  let id: String
  let action: () -> Void

  var body: some View {
    withPalette { palette in
      Button(action: action) {
        Text(title).font(.system(size: 12.5, weight: .medium)).foregroundStyle(palette.label)
          .alignmentProbe("slot|\(id)|label")
          .padding(.horizontal, 12)
          .frame(height: 26)
          .contentShape(Capsule())
      }
      .buttonStyle(.plain)
      .glassControl()
      .alignmentProbe("slot|\(id)|icon")
      .hoverHelp(help, id: id, action: action)
    }
  }
}
