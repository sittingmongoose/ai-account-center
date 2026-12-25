struct PageRecovery<Network: Equatable> {
    enum Step { case wait, reopen, show }
    private enum Loss { case closed, unreachable }

    private var active = false
    private var loss: Loss?
    private var reopenedSinceReturn = false
    private var networkKnown = false
    private var network: Network?
    private var triedNetwork: Network?
    private var networkIsUntried: Bool { network != nil && network != triedNetwork }

    mutating func started() {
        loss = nil
        triedNetwork = network
    }

    mutating func refused() {
        loss = nil
    }

    mutating func closed() -> Step {
        loss = .closed
        guard active else { return .wait }
        guard !reopenedSinceReturn else { return .show }
        reopenedSinceReturn = true
        return .reopen
    }

    mutating func unreachable() -> Step {
        loss = .unreachable
        guard active else { return .wait }
        return networkIsUntried ? .reopen : .show
    }

    mutating func reopensAfter(active now: Bool) -> Bool {
        guard now != active else { return false }
        active = now
        guard active else {
            triedNetwork = nil
            return false
        }
        reopenedSinceReturn = loss == .closed
        return loss != nil
    }

    mutating func reopensAfter(network now: Network?) -> Bool {
        network = now
        if !networkKnown {
            networkKnown = true
            triedNetwork = now
        }
        return active && loss == .unreachable && networkIsUntried
    }
}
