#if LANDSCAPE_LAB
extension LandscapeReport {
    init(before: MetalFlightSnapshot, metrics: MetalFlightSnapshot, result: LandscapeResult?, limit: Double, quality: Double,
         pointID: Int?, contact: String?, changing: Bool, clock: Double, progress: Double, cpu: Double) {
        self.init(before: before, metrics: metrics, result: result, limit: limit, quality: quality, pointID: pointID,
                  contact: contact, changing: changing, clock: clock, progress: progress, cpu: cpu,
                  resolvedDepthBytes: 0, directPacket: false, testPhases: .zero, extraCPU: 0, extraDue: false,
                  targetWork: 120, pendingWork: false, poseAge: nil, poseWait: nil, horizon: 0,
                  dispatch: 0, eyeTime: nil, eyeArrival: nil, target: 0, shown: [], poseWaitDrawn: nil,
                  deadline: 0, presentSlack: nil, hold: 0, drawCost: nil)
    }
}
#endif
