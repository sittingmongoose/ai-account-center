import CoreMedia

extension Checks {
    static func takeDurations() {
        func time(_ ticks: Int64) -> CMTime { CMTime(value: ticks, timescale: 600) }
        func expect(_ action: () throws -> Bool) {
            do {
                let result = try action()
                precondition(result)
            } catch { preconditionFailure("Rejected a valid sample") }
        }
        func reject(_ action: () throws -> CMTime) {
            do {
                _ = try action()
                preconditionFailure("Accepted an invalid sample")
            } catch TakeError.sample {} catch { preconditionFailure("Unexpected error") }
        }
        var direct = MacTakeDurations()
        expect { try direct.resolve(time(19), at: time(0), index: 0) { preconditionFailure() } == time(19) }
        for bad in [CMTime.zero, time(-1), .indefinite, .positiveInfinity] {
            reject { try direct.resolve(bad, at: time(0), index: 0) { [(time(0), time(20))] } }
        }
        var timeline = MacTakeDurations()
        let valid = [(time(21), time(19)), (time(0), time(21))]
        expect { try timeline.resolve(.invalid, at: time(0), index: 0) { valid } == time(21) }
        let equivalent = CMTime(value: 42, timescale: 1200)
        expect { try timeline.resolve(.invalid, at: equivalent, index: 1) { preconditionFailure() } == time(19) }
        expect { try timeline.resolve(time(19), at: time(21), index: 1) { preconditionFailure() } == time(19) }
        expect { timeline.complete(2) && !timeline.complete(1) && !timeline.complete(3) }
        reject { try timeline.resolve(time(20), at: time(21), index: 1) { valid } }
        reject { try timeline.resolve(.invalid, at: time(20), index: 1) { valid } }
        reject { try timeline.resolve(.invalid, at: time(1), index: 0) { valid } }
        reject { try timeline.resolve(.invalid, at: time(0), index: -1) { valid } }
        reject { try timeline.resolve(.invalid, at: time(40), index: 2) { valid } }
        reject { try timeline.resolve(.invalid, at: .indefinite, index: 1) { valid } }
        for malformed in [[], [valid[1], valid[1]], [(time(0), .invalid)], [(time(0), time(0))],
                          [(time(0), time(-2))], [(CMTime.invalid, time(1))]] {
            var source = MacTakeDurations()
            reject { try source.resolve(.invalid, at: time(0), index: 0) { malformed } }
        }
        print("PASS take timing, variable durations, reordered samples, incomplete and mismatched tables")
    }
}
