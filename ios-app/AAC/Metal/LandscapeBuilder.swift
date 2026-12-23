import Foundation
import Metal
import Synchronization

final class LandscapeDelivery: Sendable {
    private enum State {
        case preparing, finished(LandscapeScene?)
    }

    private let pending = Mutex<State>(.preparing)

    func finish(_ scene: sending LandscapeScene?) {
        let transfer = Mutex<State>(.finished(scene))
        pending.withLock { $0 = Self.drain(transfer) }
    }

    var isPreparing: Bool {
        pending.withLock { if case .preparing = $0 { true } else { false } }
    }

    var isReady: Bool {
        pending.withLock { if case .finished(.some) = $0 { true } else { false } }
    }

    func take() -> sending LandscapeScene? {
        if case .finished(let scene) = Self.drain(pending) { return scene }
        return nil
    }

    private static func drain(_ slot: borrowing Mutex<State>) -> sending State {
        slot.withLock { value in
            let result = value
            value = .finished(nil)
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
    private let wardrobe: LandscapeWardrobe

    init(device: any MTLDevice, library: any MTLLibrary, resources: URL, samples: Int,
         pipelines: [LandscapeStyle: LandscapePipeline], wardrobe: LandscapeWardrobe) {
        self.device = device
        self.library = library
        self.resources = resources
        self.samples = samples
        self.pipelines = pipelines
        self.wardrobe = wardrobe
        transfers = device.makeMTL4CommandQueue()
    }

    nonisolated func schedule(_ refresh: LandscapeRefresh, into delivery: LandscapeDelivery,
                              priority: TaskPriority) -> Task<Void, Never> {
        Task(priority: priority) {
            do {
                let next = try await make(refresh)
                try Task.checkCancellation()
                delivery.finish(next)
            } catch {
                delivery.finish(nil)
            }
        }
    }

    nonisolated func prepare(_ costumes: Set<LandscapeCostume>, _ films: [@Sendable () throws -> Void]) -> Task<Void, any Error> {
        Task(priority: .utility) {
            let cache = try LandscapePipelines(device: device, library: library, samples: samples, wardrobe: wardrobe)
            for film in films {
                try Task.checkCancellation()
                try film()
            }
            for costume in costumes {
                try Task.checkCancellation()
                _ = try cache.pipeline(costume)
            }
        }
    }

    func make(_ refresh: LandscapeRefresh) async throws -> sending LandscapeScene {
        try Task.checkCancellation()
        let cache = try LandscapePipelines(device: device, library: library, samples: samples, prepared: pipelines, wardrobe: wardrobe)
        let next = try LandscapeScene(device: device, pipelines: cache, resources: resources)
        try Task.checkCancellation()
        try next.set(refresh.json)
        try next.restore(refresh.state)
        try Task.checkCancellation()
        var frame = refresh.frame
        frame.delta = 500
        let dressed = try next.data.reusing(refresh.images) {
            try next.frame(frame, jitter: .zero, slot: 0).forProperty("costume")?.isObject == true
        }
        if dressed { try next.data.dress() }
        try Task.checkCancellation()
        if next.data.needsPreparation, let transfers {
            let uploads = try MetalFlights(queue: transfers)
            if let flight = try uploads.begin() {
                do {
                    try next.data.prepare(flight)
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
