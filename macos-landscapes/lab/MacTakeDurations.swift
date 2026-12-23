import AVFoundation
import Foundation

enum TakeError: String, Error {
    case location = "Expected a local, non-cloud movie"
    case format = "Expected one upright silent video track"
    case duration = "Take duration does not match the requested seconds"
    case reader = "Cannot decode local take"
    case sample = "Invalid take image, dimensions or timestamp"
    case eof = "Take ended early or failed to decode"
    case clock = "Invalid take clock"
}

struct MacTakeDurations {
    typealias Entry = (pts: CMTime, length: CMTime)
    private var entries: [Entry]?

    static func read(asset: AVAsset, track: AVAssetTrack) throws -> [Entry] {
        let source = try AVAssetReader(asset: asset)
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: nil)
        output.alwaysCopiesSampleData = false
        guard source.canAdd(output) else { throw TakeError.reader }
        source.add(output)
        guard source.startReading() else { throw TakeError.reader }
        defer { if source.status == .reading { source.cancelReading() } }
        var entries = [Entry]()
        while let sample = output.copyNextSampleBuffer() {
            for index in 0..<CMSampleBufferGetNumSamples(sample) {
                var timing = CMSampleTimingInfo()
                guard CMSampleBufferDataIsReady(sample),
                      CMSampleBufferGetSampleTimingInfo(sample, at: index, timingInfoOut: &timing) == noErr else {
                    throw TakeError.sample
                }
                entries.append((timing.presentationTimeStamp, timing.duration))
            }
        }
        guard source.status == .completed else { throw TakeError.eof }
        return entries
    }

    mutating func resolve(_ length: CMTime, at pts: CMTime, index: Int, load: () throws -> [Entry]) throws -> CMTime {
        guard pts.isNumeric, index >= 0 else { throw TakeError.sample }
        if length.isValid {
            guard length.isNumeric, length > .zero else { throw TakeError.sample }
            if entries == nil { return length }
        }
        if entries == nil {
            let source = try load()
            guard source.allSatisfy({ $0.pts.isNumeric && $0.length.isNumeric && $0.length > .zero }) else {
                throw TakeError.sample
            }
            let ordered = source.sorted { $0.pts < $1.pts }
            guard zip(ordered, ordered.dropFirst()).allSatisfy({ $0.pts < $1.pts }) else { throw TakeError.sample }
            entries = ordered
        }
        guard let entries, entries.indices.contains(index), entries[index].pts == pts else { throw TakeError.sample }
        let recorded = entries[index].length
        guard !length.isValid || length == recorded else { throw TakeError.sample }
        return recorded
    }

    func complete(_ count: Int) -> Bool { entries.map { $0.count == count } ?? true }
}
