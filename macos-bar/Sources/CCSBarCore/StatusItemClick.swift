import CoreGraphics
import Foundation

public enum StatusItemClick {
  public static func isOutsideClick(at point: CGPoint, buttonFrame: CGRect, buttonActs: Bool) -> Bool {
    if buttonActs && buttonFrame.contains(point) { return false }
    return true
  }
}
