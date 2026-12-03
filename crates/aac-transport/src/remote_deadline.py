import os
import select
import signal
import sys
import time


CHILDREN = '/proc/thread-self/children'
READY = b'AAC-REMOTE/1\n'
PR_SET_CHILD_SUBREAPER = 36
DEADLINE_EXCEEDED = 124
SUPERVISOR_FAILED = 125
stopping = False


def stop(_signal, _frame):
    global stopping
    stopping = True


def child_pids():
    with open(CHILDREN, encoding='ascii') as children:
        return [int(pid) for pid in children.read().split()]


def write_all(fd, data):
    view = memoryview(data)
    while view:
        view = view[os.write(fd, view):]


def kill_descendants():
    reap_by = time.monotonic() + 2
    while time.monotonic() < reap_by:
        for pid in child_pids():
            try:
                os.kill(pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
        try:
            while os.waitpid(-1, os.WNOHANG)[0]:
                pass
        except ChildProcessError:
            return True
        time.sleep(.002)
    return False


def poll_delay(end):
    return min(10, max(0, (end - time.monotonic_ns() + 999999) // 1000000))


def read_budget(end):
    budget = bytearray()
    poll = select.poll()
    poll.register(0, select.POLLIN)
    while len(budget) < 8 and not stopping and time.monotonic_ns() < end:
        if poll.poll(poll_delay(end)):
            part = os.read(0, 8 - len(budget))
            if not part:
                break
            budget.extend(part)
    return int.from_bytes(budget, 'little') if len(budget) == 8 else 0


def launch(argv, end):
    stdout_in, stdout_out = os.pipe2(os.O_CLOEXEC)
    stderr_in, stderr_out = os.pipe2(os.O_CLOEXEC)
    setup_in, setup_out = os.pipe2(os.O_CLOEXEC)
    pid = os.fork()
    if pid == 0:
        try:
            os.setsid()
            os.dup2(stdout_out, 1)
            os.dup2(stderr_out, 2)
            for signum in (signal.SIGPIPE, signal.SIGXFSZ):
                signal.signal(signum, signal.SIG_DFL)
            if not argv:
                raise OSError('empty remote command')
        except OSError:
            os.write(setup_out, b'!')
            os._exit(SUPERVISOR_FAILED)
        if stopping or time.monotonic_ns() >= end:
            os.write(setup_out, b't')
            os._exit(DEADLINE_EXCEEDED)
        try:
            os.execvp(argv[0], argv)
        except FileNotFoundError:
            os._exit(127)
        except OSError:
            os._exit(126)

    for fd in (stdout_out, stderr_out, setup_out):
        os.close(fd)
    devnull = os.open(os.devnull, os.O_RDONLY)
    if devnull != 0:
        os.dup2(devnull, 0)
        os.close(devnull)
    return pid, {stdout_in: 1, stderr_in: 2}, setup_in


def relay(pid, sources, setup, end):
    pending = {}
    status = None
    try:
        while not stopping and time.monotonic_ns() < end:
            if status is None:
                finished, exit_status = os.waitpid(pid, os.WNOHANG)
                if finished:
                    status = os.WEXITSTATUS(exit_status) if os.WIFEXITED(exit_status) else 128 + os.WTERMSIG(exit_status)
            if status is not None and setup is None and not sources and not pending:
                return status

            poll = select.poll()
            if setup is not None:
                poll.register(setup, select.POLLIN)
            for source, sink in sources.items():
                if sink not in pending:
                    poll.register(source, select.POLLIN)
            for sink in pending:
                poll.register(sink, select.POLLOUT)

            for fd, _ in poll.poll(poll_delay(end)):
                if stopping or time.monotonic_ns() >= end:
                    return None
                if fd == setup:
                    marker = os.read(fd, 1)
                    if marker == b't':
                        return None
                    if marker:
                        raise OSError('remote command setup failed')
                    os.close(fd)
                    setup = None
                elif fd in sources:
                    data = os.read(fd, 65536)
                    if data:
                        pending[sources[fd]] = memoryview(data)
                    else:
                        os.close(fd)
                        del sources[fd]
                else:
                    try:
                        written = os.write(fd, pending[fd])
                    except BlockingIOError:
                        continue
                    remaining = pending[fd][written:]
                    if remaining:
                        pending[fd] = remaining
                    else:
                        del pending[fd]

        return None
    finally:
        if setup is not None:
            os.close(setup)
        for source in list(sources):
            os.close(source)


def run_remote(tag, max_budget_ms, argv):
    if (
        sys.version_info < (3, 7)
        or not all(hasattr(os, name) for name in ('pipe2', 'get_blocking', 'set_blocking'))
        or not hasattr(time, 'monotonic_ns')
        or not hasattr(select, 'poll')
    ):
        fail_startup(b'no-python')
    try:
        child_pids()
    except (OSError, ValueError):
        fail_startup(b'no-children')
    try:
        import ctypes
        libc = ctypes.CDLL(None, use_errno=True)
        libc.prctl.argtypes = [ctypes.c_int, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong]
        subreaper = libc.prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) == 0
    except (ImportError, AttributeError, OSError):
        subreaper = False
    if not subreaper:
        fail_startup(b'no-subreaper')

    signal.signal(signal.SIGCHLD, signal.SIG_DFL)
    for signum in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
        signal.signal(signum, stop)

    ready_at = time.monotonic_ns()
    write_all(1, READY + tag)
    max_end = ready_at + max_budget_ms * 1000000
    budget = read_budget(max_end)
    if stopping and time.monotonic_ns() < max_end:
        return SUPERVISOR_FAILED
    end = ready_at + min(budget, max_budget_ms) * 1000000
    if time.monotonic_ns() >= end:
        return DEADLINE_EXCEEDED

    blocking = {fd: os.get_blocking(fd) for fd in (1, 2)}
    try:
        for fd in blocking:
            os.set_blocking(fd, False)
        pid, sources, setup = launch(argv, end)
        result = relay(pid, sources, setup, end)
        if result is not None:
            sys.exit(result)
    except OSError:
        kill_descendants()
        return SUPERVISOR_FAILED
    finally:
        for fd, was_blocking in blocking.items():
            os.set_blocking(fd, was_blocking)
    interrupted = stopping and time.monotonic_ns() < end
    reaped = kill_descendants()
    if interrupted or not reaped:
        return SUPERVISOR_FAILED
    return DEADLINE_EXCEEDED


def fail_startup(reason):
    payload = reason + b'\n'
    if hasattr(os, 'get_blocking') and hasattr(select, 'poll') and hasattr(time, 'monotonic_ns'):
        report_failure(payload, SUPERVISOR_FAILED)
    try:
        write_all(2, payload)
    except OSError:
        pass
    sys.exit(SUPERVISOR_FAILED)


def report_failure(tag, code):
    was_blocking = None
    try:
        was_blocking = os.get_blocking(2)
        os.set_blocking(2, False)
        view = memoryview(tag)
        poll = select.poll()
        poll.register(2, select.POLLOUT)
        flush_by = time.monotonic_ns() + 1000000000
        while view:
            remaining_ms = (flush_by - time.monotonic_ns() + 999999) // 1000000
            if remaining_ms <= 0:
                break
            events = poll.poll(min(10, remaining_ms))
            if not events:
                continue
            _, mask = events[0]
            if mask & (select.POLLERR | select.POLLHUP | select.POLLNVAL):
                break
            if not (mask & select.POLLOUT):
                continue
            try:
                written = os.write(2, view)
            except BlockingIOError:
                time.sleep(.001)
                continue
            if written <= 0:
                break
            view = view[written:]
    except OSError:
        pass
    finally:
        if was_blocking is not None:
            try:
                os.set_blocking(2, was_blocking)
            except OSError:
                pass
    sys.exit(code)


failure_tag = os.urandom(16)
try:
    failure_code = run_remote(failure_tag, int(sys.argv[2]), sys.argv[3:])
except (OSError, ValueError):
    failure_code = SUPERVISOR_FAILED
report_failure(failure_tag, failure_code)
