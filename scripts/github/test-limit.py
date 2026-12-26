import os
import signal
import subprocess
import sys
import time


def tail_text(*parts):
    for part in parts:
        if part:
            sys.stdout.write(part[-6000:])


def run_cargo(args, tail, wait):
    started = subprocess.Popen(
        ['cargo', 'test', *args, '--', *tail],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=True,
    )
    try:
        out, err = started.communicate(timeout=wait)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(started.pid, signal.SIGKILL)
        except OSError:
            pass
        try:
            out, err = started.communicate(timeout=30)
        except subprocess.TimeoutExpired as left:
            out, err = left.output or '', left.stderr or ''
        return None, out, err
    return started.returncode, out, err


def main():
    each = float(sys.argv[1])
    whole = float(sys.argv[2])
    step = sys.argv[3]
    rest = sys.argv[4:]
    if rest[:2] != ['cargo', 'test']:
        print('usage: test-limit.py <each> <whole> <step> cargo test [args] [-- filters]')
        return 2
    rest = rest[2:]
    if '--' in rest:
        at = rest.index('--')
        args, filters = rest[:at], rest[at + 1:]
    else:
        args, filters = rest, []

    built = subprocess.run(
        ['cargo', 'test', *args, '--no-run'], capture_output=True, text=True
    )
    if built.returncode:
        tail_text(built.stdout, built.stderr)
        print(f'{step}: the tests could not be built', flush=True)
        return 1

    code, out, err = run_cargo(args, [*filters, '--list'], 600)
    if code != 0:
        tail_text(out, err)
        print(f'{step}: the tests could not be listed', flush=True)
        return 1
    names = [
        line.rsplit(': ', 1)[0]
        for line in out.splitlines()
        if line.endswith(': test')
    ]
    print(f'{step}: {len(names)} tests, each within {each:.0f}s', flush=True)

    started = time.monotonic()
    failed = 0
    for name in names:
        if time.monotonic() - started > whole:
            print(
                f'{step}: the {whole:.0f}s limit ended the step before {name}',
                flush=True,
            )
            return 1
        code, out, err = run_cargo(args, ['--exact', name], each)
        if code is None:
            print(
                f'{step}: the test that stands is {name}, over {each:.0f}s',
                flush=True,
            )
            return 1
        if code != 0:
            failed += 1
            tail_text(out, err)
        print(f'{step}: {name} {"failed" if code else "ok"}', flush=True)

    print(f'{step}: {len(names)} tests, {failed} failed', flush=True)
    return 1 if failed else 0


sys.exit(main())
