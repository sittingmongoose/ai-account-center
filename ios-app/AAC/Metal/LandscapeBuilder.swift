import Foundation
import Metal
import Synchronization

final class LandscapeDelivery: Sendable {
    private let pending = Mutex<LandscapeScene?>(nil)

    func put(_ scene: sending LandscapeScene) {
        let transfer = Mutex<LandscapeScene?>(scene)
        pending.withLock { $0 = Self.drain(transfer) }
    }

    var isReady: Bool { pending.withLock { $0 != nil } }

    func take() -> sending LandscapeScene? {
        Self.drain(pending)
    }

    private static func drain(_ slot: borrowing Mutex<LandscapeScene?>) -> sending LandscapeScene? {
        slot.withLock { value in
            let result = value
            value = nil
            return result
        }
    }
}

struct LandscapeRefresh: Sendable {
    let json: String
    let state: String
    let frame: LandscapeFrame
    let images: Set<String>
}

actor LandscapeBuilder {
    private let device: any MTLDevice
    private let library: any MTLLibrary
    private let resources: URL
    private let samples: Int
    private let transfers: (any MTL4CommandQueue)?
    private let pipelines: [LandscapeStyle: LandscapePipeline]

    init(device: any MTLDevice, library: any MTLLibrary, resources: URL, samples: Int,
         pipelines: [LandscapeStyle: LandscapePipeline]) {
        self.device = device
        self.library = library
        self.resources = resources
        self.samples = samples
        self.pipelines = pipelines
        transfers = device.makeMTL4CommandQueue()
    }

    func make(_ refresh: LandscapeRefresh) async throws -> sending LandscapeScene {
        try Task.checkCancellation()
        let cache = try LandscapePipelines(device: device, library: library, samples: samples, prepared: pipelines)
        let next = try LandscapeScene(device: device, pipelines: cache, resources: resources)
        try Task.checkCancellation()
        try next.set(refresh.json)
        try next.restore(refresh.state)
        try Task.checkCancellation()
        var frame = refresh.frame
        frame.delta = 500
        try next.data.reusing(refresh.images) {
            _ = try next.frame(frame, jitter: .zero, slot: 0)
        }
        try Task.checkCancellation()
        if next.data.needsMipmaps, let transfers {
            let uploads = try MetalFlights(queue: transfers)
            if let flight = try uploads.begin() {
                do {
                    try next.data.prepare(flight.commandBuffer, flight.residency)
                    let success: Bool = try await withCheckedThrowingContinuation { continuation in
                        do {
                            try uploads.submit(flight) { continuation.resume(returning: $0) }
                        } catch {
                            continuation.resume(throwing: error)
                        }
                    }
                    guard success else { throw LandscapeFailure.unavailable }
                } catch {
                    uploads.abort(flight)
                    throw error
                }
                next.data.submitted()
                try Task.checkCancellation()
            }
        }
        return next
    }
}
