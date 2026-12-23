import Darwin
import Foundation

@main
struct CounterChecks {
    typealias Fields = LabProcessCounters.Fields

    static func main() throws {
        let lab = "LANDSCAPE_LAB"
        let flag = "LANDSCAPE_PROCESS_COUNTERS"
        for env in [[:], [lab: "1"], [flag: "1"], [lab: "0", flag: "1"], [lab: "1", flag: "true"], [lab: "1", flag: "0"]] {
            precondition(LabProcessCounters(environment: env) == nil)
        }
        var sampler = LabProcessCounters(environment: [lab: "1", flag: "1"])!
        let vmWords = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.stride)
        let wakeWords = mach_msg_type_number_t(MemoryLayout<task_power_info_data_t>.size / MemoryLayout<integer_t>.stride)
        func take(_ time: Double, _ user: Double, _ system: Double, _ interrupts: UInt64, _ idle: UInt64,
                  cpu: Bool = true, bytes: UInt64 = 0, vmResult: kern_return_t = KERN_SUCCESS,
                  vmCount: mach_msg_type_number_t? = nil, wakeResult: kern_return_t = KERN_SUCCESS,
                  wakeCount: mach_msg_type_number_t? = nil) -> Fields {
            var vm = task_vm_info_data_t()
            vm.phys_footprint = bytes
            var wake = task_power_info_data_t()
            wake.task_interrupt_wakeups = interrupts
            wake.task_platform_idle_wakeups = idle
            let report = sampler.sample(at: time, cpu: cpu ? (user, system) : nil,
                                        vm: vm, result: vmResult, words: vmCount ?? vmWords,
                                        wakeups: (wake, wakeResult, wakeCount ?? wakeWords))
            precondition(JSONSerialization.isValidJSONObject(report))
            return report
        }
        func check(_ report: Fields, _ key: String, _ status: String, _ value: NSNumber? = nil, _ delta: NSNumber? = nil) {
            let item = report[key] as! Fields
            precondition(item["status"] as? String == status, key)
            precondition(item["value"] as? NSNumber == value, key)
            precondition(item["delta"] as? NSNumber == delta, key)
        }
        let first = take(1, 0, 0, 0, 0, bytes: 90)
        precondition(first["scope"] as? String == "self" && first["intervalSeconds"] == nil)
        for key in ["userSeconds", "systemSeconds", "interruptWakeups", "platformIdleWakeups"] {
            check(first, key, "baseline", 0)
        }
        check(first, "footprintBytes", "ok", 90)
        let zero = take(2.5, 1.25, 0, 0, 0)
        precondition(zero["intervalSeconds"] as? Double == 1.5)
        check(zero, "footprintBytes", "ok", 0)
        check(zero, "userSeconds", "ok", 1.25, 1.25)
        check(zero, "systemSeconds", "ok", 0, 0)
        check(zero, "interruptWakeups", "ok", 0, 0)
        check(zero, "platformIdleWakeups", "ok", 0, 0)
        let high = take(4, 2, 3, UInt64.max, 9)
        check(high, "interruptWakeups", "ok", NSNumber(value: UInt64.max), NSNumber(value: UInt64.max))
        let restart = take(5, 1, 4, 0, 10)
        check(restart, "userSeconds", "reset", 1)
        check(restart, "systemSeconds", "ok", 4, 1)
        check(restart, "interruptWakeups", "reset", 0)
        check(restart, "platformIdleWakeups", "ok", 10, 1)
        let other = take(6, 2, 1, 2, 1)
        check(other, "userSeconds", "ok", 2, 1)
        check(other, "systemSeconds", "reset", 1)
        check(other, "interruptWakeups", "ok", 2, 2)
        check(other, "platformIdleWakeups", "reset", 1)
        let failed = take(7, 4, 2, 4, 4, bytes: 123, vmResult: KERN_FAILURE, wakeResult: KERN_INVALID_ARGUMENT)
        check(failed, "userSeconds", "ok", 4, 2)
        check(failed, "footprintBytes", "unavailable")
        check(failed, "interruptWakeups", "unavailable")
        check(failed, "platformIdleWakeups", "unavailable")
        precondition(failed["wakeupsKernReturn"] as? kern_return_t == KERN_INVALID_ARGUMENT)
        let short = take(8, 5, 3, 6, 5, vmCount: 0, wakeCount: wakeWords - 1)
        check(short, "interruptWakeups", "unavailable")
        check(short, "footprintBytes", "unavailable")
        check(short, "systemSeconds", "ok", 3, 1)
        let noCPU = take(9, 6, 4, 8, 6, cpu: false)
        check(noCPU, "userSeconds", "unavailable")
        check(noCPU, "systemSeconds", "unavailable")
        check(noCPU, "interruptWakeups", "baseline", 8)
        let returned = take(10, 7, 5, 11, 7)
        check(returned, "userSeconds", "baseline", 7)
        check(returned, "platformIdleWakeups", "ok", 7, 1)
        for time in [10.0, 8.0] {
            let back = take(time, 8, 6, 12, 7)
            precondition(back["clockReset"] as? Bool == true && back["intervalSeconds"] == nil)
            check(back, "interruptWakeups", "baseline", 12)
        }
        sampler.reset()
        let resumed = take(100, 12, 8, 20, 10)
        precondition(resumed["intervalSeconds"] == nil)
        check(resumed, "systemSeconds", "baseline", 8)
        let next = take(102, 13, 9, 24, 10)
        check(next, "interruptWakeups", "ok", 24, 4)
        check(next, "platformIdleWakeups", "ok", 10, 0)
        precondition(next["sequence"] as? Int == (resumed["sequence"] as! Int) + 1)
        let actual = LabProcessCounters.readWakeups()
        let summary: Fields = ["checks": "passed", "hostWakeupReturn": actual.result, "hostWakeupWords": actual.words,
                               "stateStrideBytes": MemoryLayout<LabProcessCounters>.stride,
                               "syntheticReportBytes": try JSONSerialization.data(withJSONObject: next).count]
        print(String(decoding: try JSONSerialization.data(withJSONObject: summary), as: UTF8.self))
    }
}
