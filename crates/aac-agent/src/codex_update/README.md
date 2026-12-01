# Codex app-server restart on Ubuntu

An explicit update of the managed standalone Codex CLI can start an app server
at the local control socket when the socket is free. The updater records its
direct child's identity in a private file in the app update state directory.
When running as a user service, the updater launches a dedicated transient
service and records the service's main process.

Later updates use the recorded PID, start ticks, executable device and inode,
Codex home, boot, PID namespace and launch ID to prove ownership. Idle and
readiness checks use the recorded process's Unix socket peer PID. Stop requires
a pidfd and rechecks the record before each signal. A kernel without pidfd
support leaves the helper running.

The updater leaves SSH proxies, hand-started servers, terminal sessions and the
desktop running. If the control socket is occupied by an unowned helper, the
updated row reports that a manual restart is needed. Legacy desktop restart
markers still surface a request to reopen the desktop.
