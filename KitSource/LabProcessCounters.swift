#if LANDSCAPE_LAB
import Darwin

struct LabProcessCounters {
    typealias Fields = [String: Any]
    typealias Wakeups = (info: task_power_info_data_t, result: kern_return_t, words: mach_msg_type_number_t)

    private struct Sample {
        let time: Double
        let user: Double?
        let system: Double?
        let interrupts: UInt64?
        let platformIdle: UInt64?
    }

    private var previous: Sample?
    private var sequence = 0

    init?(environment: [String: String]) {
        guard environment["LANDSCAPE_LAB"] == "1", environment["LANDSCAPE_PROCESS_COUNTERS"] == "1" else { return nil }
    }

    mutating func reset() {
        previous = nil
    }

    static func readWakeups() -> Wakeups {
        var info = task_power_info_data_t()
        let capacity = MemoryLayout<task_power_info_data_t>.size / MemoryLayout<integer_t>.stride
        var count = mach_msg_type_number_t(capacity)
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: capacity) {
                task_info(mach_task_self_, task_flavor_t(TASK_POWER_INFO), $0, &count)
            }
        }
        return (info, result, count)
    }

    private static func counter<T: Numeric & Comparable>(_ value: T?, after prior: T?) -> Fields {
        guard let value else { return ["status": "unavailable"] }
        guard let prior else { return ["status": "baseline", "value": value] }
        guard value >= prior else { return ["status": "reset", "value": value] }
        return ["status": "ok", "value": value, "delta": value - prior]
    }

    private static func footprint(_ vm: task_vm_info_data_t, result: kern_return_t, words: mach_msg_type_number_t) -> Fields {
        guard result == KERN_SUCCESS else { return ["status": "unavailable", "kernReturn": result] }
        let size = MemoryLayout<task_vm_info_data_t>.size
        let end = MemoryLayout<task_vm_info_data_t>.offset(of: \.phys_footprint).map {
            $0 + MemoryLayout.size(ofValue: vm.phys_footprint)
        } ?? size
        let returned = Int(words) * MemoryLayout<integer_t>.stride
        guard (end...size).contains(returned) else { return ["status": "unavailable", "unexpectedWords": words] }
        return ["status": "ok", "value": vm.phys_footprint]
    }

    mutating func sample(at now: Double, cpu: (user: Double, system: Double)?,
                         vm: task_vm_info_data_t, result: kern_return_t, words: mach_msg_type_number_t,
                         wakeups: Wakeups = LabProcessCounters.readWakeups()) -> Fields {
        sequence += 1
        var fields: Fields = ["scope": "self", "sequence": sequence]
        if let previous, now > previous.time {
            fields["intervalSeconds"] = now - previous.time
        } else if previous != nil {
            fields["clockReset"] = true
            reset()
        }
        let readable = wakeups.result == KERN_SUCCESS &&
            Int(wakeups.words) * MemoryLayout<integer_t>.stride == MemoryLayout<task_power_info_data_t>.size
        if wakeups.result != KERN_SUCCESS {
            fields["wakeupsKernReturn"] = wakeups.result
        } else if !readable {
            fields["wakeupsUnexpectedWords"] = wakeups.words
        }
        let current = Sample(time: now, user: cpu?.user, system: cpu?.system,
                             interrupts: readable ? wakeups.info.task_interrupt_wakeups : nil,
                             platformIdle: readable ? wakeups.info.task_platform_idle_wakeups : nil)
        fields["userSeconds"] = Self.counter(current.user, after: previous?.user)
        fields["systemSeconds"] = Self.counter(current.system, after: previous?.system)
        fields["interruptWakeups"] = Self.counter(current.interrupts, after: previous?.interrupts)
        fields["platformIdleWakeups"] = Self.counter(current.platformIdle, after: previous?.platformIdle)
        fields["footprintBytes"] = Self.footprint(vm, result: result, words: words)
        previous = current
        return fields
    }
}
#endif
