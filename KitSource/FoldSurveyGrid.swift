import CoreGraphics
import Foundation

struct FoldSurveyGrid {
    static let panel = CGRect(x: 0, y: 0, width: 110.93, height: 157.72)
    let pitch: CGSize
    let quiet: CGFloat?

    init(quietMillimeters: String?) {
        if let value = quietMillimeters.flatMap(Double.init), value.isFinite {
            pitch = CGSize(width: 18, height: 17.5)
            quiet = CGFloat(min(9, max(2, value)))
        } else {
            pitch = CGSize(width: 22, height: 18.5)
            quiet = nil
        }
    }

    func marks(edgesOnly: Bool) -> [(id: Int, center: CGPoint)] {
        let ids = edgesOnly ? [0, 4, 35, 39] : Array(0..<40)
        return ids.map { id in
            let row = id / 5
            let offset = 10.5 + CGFloat(row < 4 ? 3 - row : row - 4) * pitch.height
            let center = CGPoint(x: Self.panel.midX + CGFloat(id % 5 - 2) * pitch.width,
                                 y: Self.panel.midY + (row < 4 ? -offset : offset))
            return (id, center)
        }
    }
}
