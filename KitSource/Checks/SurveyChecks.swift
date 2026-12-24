import CoreGraphics
import Foundation

@main
struct SurveyChecks {
    static func main() {
        let panel = FoldSurveyGrid.panel
        precondition(panel == CGRect(x: 0, y: 0, width: 110.93, height: 157.72))
        for (setting, quiet) in [(nil, nil), ("", nil), ("nan", nil), ("inf", nil), ("-1", 2.0), ("7", 7.0), ("11", 9.0)] as [(String?, CGFloat?)] {
            let grid = FoldSurveyGrid(quietMillimeters: setting)
            precondition(grid.quiet == quiet)
            let full = grid.marks(edgesOnly: false)
            let corners = grid.marks(edgesOnly: true)
            precondition(full.map(\.id) == Array(0..<40))
            precondition(corners.map(\.id) == [0, 4, 35, 39])
            let xs: [CGFloat] = quiet == nil ? [-44, -22, 0, 22, 44] : [-36, -18, 0, 18, 36]
            let ys: [CGFloat] = quiet == nil ? [-66, -47.5, -29, -10.5, 10.5, 29, 47.5, 66] : [-63, -45.5, -28, -10.5, 10.5, 28, 45.5, 63]
            for (id, center) in full + corners {
                precondition(abs(center.x - 55.465 - xs[id % 5]) < 1e-9)
                precondition(abs(center.y - 78.86 - ys[id / 5]) < 1e-9)
                precondition(center == full[id].center)
                precondition(panel.insetBy(dx: 7, dy: 7).contains(center))
                if quiet == 7 { precondition(panel.insetBy(dx: 14, dy: 14).contains(center)) }
            }
        }
        print("PASS survey grid, 280 board positions and 28 visible corner positions")
    }
}
