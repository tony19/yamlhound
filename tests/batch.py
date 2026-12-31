"""Runs a Python program many times without paying for startup each time.

Used by run.py, which starts it as `python batch.py SCRIPT`. It imports the
program once (by running it with --version), then forks for every request. Each
child runs the script from the top, and exits through the interpreter's normal
shutdown, so exit codes, flushing and tracebacks come from Python itself.
Nothing a case does can reach another case.

Requests and replies are lines of JSON on stdin and stdout.
"""

import gc
import io
import json
import os
import signal
import sys
import types

HERE = __file__    # Python removes __file__ before it calls the excepthook


def limit(pid, timeout):
    """Wait for pid. Returns (exit code, or -signal, and if it was killed)."""
    killed = []

    def kill(_signum, _frame):
        killed.append(True)
        os.kill(pid, signal.SIGKILL)

    old = signal.signal(signal.SIGALRM, kill)
    signal.setitimer(signal.ITIMER_REAL, timeout)
    try:
        _, status = os.waitpid(pid, 0)
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, old)
    return os.waitstatus_to_exitcode(status), bool(killed)


def redirect(stdin, stdout, stderr):
    write = os.O_WRONLY | os.O_CREAT | os.O_TRUNC
    for fd, path, flags in ((0, stdin, os.O_RDONLY), (1, stdout, write),
                            (2, stderr, write)):
        opened = os.open(path, flags, 0o600)
        os.dup2(opened, fd)
        os.close(opened)


def run_main(code, script):
    main = types.ModuleType('__main__')
    main.__file__ = script
    main.__builtins__ = __builtins__
    sys.modules['__main__'] = main
    exec(code, main.__dict__)


def hide_this_file(kind, value, tb):
    while tb and tb.tb_frame.f_code.co_filename == HERE:
        tb = tb.tb_next
    sys.__excepthook__(kind, value.with_traceback(tb), tb)


def serve(script, code):
    """Handles requests. Returns only in a child that has a case to run."""
    requests = os.fdopen(os.dup(0), 'r')
    replies = os.fdopen(os.dup(1), 'w')
    os.dup2(2, 1)
    replies.write('ready\n')
    replies.flush()
    while line := requests.readline():
        job = json.loads(line)
        pid = os.fork()
        if pid == 0:
            redirect(job['stdin'], job['stdout'], job['stderr'])
            os.environ.clear()
            os.environ.update(job['env'])
            os.chdir(job['cwd'])
            sys.argv = [script, *job['argv']]
            return
        replies.write(json.dumps(limit(pid, job['timeout'])) + '\n')
        replies.flush()
    os._exit(0)


if __name__ == '__main__':
    SCRIPT = sys.argv[1]
    sys.path[0] = os.path.dirname(os.path.abspath(SCRIPT))
    with open(SCRIPT, 'rb') as f:
        CODE = compile(f.read(), SCRIPT, 'exec')
    OUT, sys.stdout = sys.stdout, io.TextIOWrapper(io.BytesIO())
    sys.argv = [SCRIPT, '--version']
    try:
        run_main(CODE, SCRIPT)
    except SystemExit:
        pass
    sys.stdout = OUT
    gc.freeze()
    sys.excepthook = hide_this_file
    serve(SCRIPT, CODE)
    run_main(CODE, SCRIPT)
