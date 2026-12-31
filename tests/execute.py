"""Runs programs on cases, in parallel, with a cache for the Python ones.

run.py and check.py decide what to compare. The cache depends on this file,
cases.py and batch.py, so change them only for a reason: it costs every user a
few minutes to fill it again.
"""

import concurrent.futures
import glob
import hashlib
import json
import multiprocessing
import os
import pickle
import pty
import re
import shutil
import signal
import sqlite3
import subprocess
import tempfile
import threading
import time
import zlib

import batch
import cases

REF = os.path.realpath(os.path.join(cases.CACHE, 'ref'))
PYTHON = os.path.join(REF, 'bin', 'python')
SCRIPTS = {
    'original': os.path.join(REF, 'bin', 'yamllint'),
    'reference': os.path.realpath(
        os.path.join(cases.ROOT, 'reference', 'yamlhound_ref.py')),
}
RESULTS = os.path.join(cases.CACHE, 'results')
KEEP_DAYS = 7
TRACEBACK = re.compile(rb'^Traceback \(most recent call last\):$', re.M)
# Python reads these when it starts, so batching can't apply them.
STARTUP_ENV = ('PYTHON', 'LC_', 'LANG')
TTY_END = b'\0end of the output\0'


class Unusable(Exception):
    """The run can't start, or its results can't be trusted."""


def sha(data):
    return hashlib.sha256(data).hexdigest()


def file_hash(path):
    with open(path, 'rb') as f:
        return sha(f.read())


class Program:
    """What to run: "original", "reference" or the path of a port.

    A port can also be a .py file. It is batched like the reference but never
    cached, which makes it practical to plant bugs in a copy of the reference.
    """

    def __init__(self, spec, flags=(), single=False, fresh=False):
        known = SCRIPTS.get(spec)
        self.kind = spec if known else 'port'
        self.path = known or os.path.abspath(spec)
        self.python = bool(known) or self.path.endswith('.py')
        self.flags = list(flags)
        self.single = single
        self.fresh = fresh or single
        if not os.path.isfile(self.path):
            raise Unusable(f'{spec}: {self.path} does not exist')
        if not self.python and not os.access(self.path, os.X_OK):
            raise Unusable(f'{spec}: {self.path} is not executable')
        self.version = self.find_version()
        self.cache = known and os.path.join(
            RESULTS, f'{self.kind}-{self.version[:16]}.sqlite')

    def find_version(self):
        """Hash of all the code that can affect a result."""
        if self.kind == 'port':
            return file_hash(self.path)
        interpreter = subprocess.run(
            [PYTHON, '-c', 'import sys; print(sys.version, sys.platform)'],
            capture_output=True, text=True, check=True).stdout
        found = {'python': interpreter, 'main': file_hash(self.path)}
        for module in (batch, cases, __import__(__name__)):
            found[module.__name__] = file_hash(module.__file__)
        folders = glob.glob(os.path.join(REF, 'lib', '*', 'site-packages'))
        if self.kind == 'reference':
            folders.append(os.path.dirname(self.path))
        for folder in folders:
            for where, _dirs, names in os.walk(folder):
                for name in names:
                    if not name.endswith(('.pyc', '.md')):
                        path = os.path.join(where, name)
                        found[os.path.relpath(path, folder)] = file_hash(path)
        return sha(json.dumps(found, sort_keys=True).encode())

    def command(self):
        return [PYTHON, self.path] if self.python else [self.path]

    def same_as(self, other):
        return (self.path, self.flags) == (other.path, other.flags)


def open_cache(path):
    os.makedirs(RESULTS, exist_ok=True)
    db = sqlite3.connect(path, timeout=60)
    db.execute('create table if not exists results (key text primary key, '
               'value blob)')
    os.utime(path)      # still in use, see remove_old
    return db


def remove_old(pattern):
    """Remove what no run has used for a week. Others may use the rest."""
    for path in glob.glob(pattern):
        if time.time() - os.path.getmtime(path) > KEEP_DAYS * 86400:
            if os.path.isdir(path):
                shutil.rmtree(path, ignore_errors=True)
            else:
                os.unlink(path)


class Worker:
    """Runs cases, one at a time, in its own process."""

    def __init__(self, programs, folder, timeout, judge=None):
        self.programs = programs
        self.folder = os.path.join(folder, str(os.getpid()))
        os.makedirs(self.folder)
        self.timeout = timeout
        self.judge = judge
        self.count = 0
        self.servers = {}
        self.caches = {p.cache: open_cache(p.cache)
                       for p in programs if p.cache and not p.fresh}

    def run(self, case):
        """Returns ([output per program], [(cache path, key, output)])."""
        self.count += 1
        folder = os.path.join(self.folder, str(self.count))
        place = cases.materialize(case, folder)
        outputs, new = [], []
        try:
            key = cases.digest(case) + listing(case, folder)
            for program in self.programs:
                full = f'{key} {program.flags}'
                if program.cache and not program.fresh:
                    row = self.caches[program.cache].execute(
                        'select value from results where key = ?',
                        (full,)).fetchone()
                    if row:
                        outputs.append(pickle.loads(zlib.decompress(row[0])))
                        continue
                out = self.settled(program, case, place, folder)
                outputs.append(out)
                if program.cache and not program.single and not out['error']:
                    new.append((program.cache, full, out))
        finally:
            cases.remove(folder, case)
        return outputs, new

    def settled(self, program, case, place, folder):
        """Run it, more than once if one result isn't enough."""
        out = self.start(program, case, place, folder)
        if program.kind == 'original' and has_traceback(out):
            # It could be the machine and not the input. Only a result that
            # comes twice in a row counts.
            for _ in range(3):
                before, out = out, self.start(program, case, place, folder)
                if out == before:
                    return out
            return {**out, 'error': 'unstable'}
        if program.kind == 'port':
            for _ in range(case.get('repeat', 1) - 1):
                again = self.start(program, case, place, folder)
                if again != out:
                    return {**again, 'error': 'unstable'}
        return out

    def start(self, program, case, place, folder):
        argv, env, cwd, stdin = place
        argv = [*program.flags, *argv]
        stdout = os.path.join(self.folder, 'stdout')
        stderr = os.path.join(self.folder, 'stderr')
        if case['tty']:
            out = self.run_tty(program, argv, env, cwd, stdin)
        elif program.single or not program.python or any(
                name.startswith(STARTUP_ENV) for name in case['env']):
            with open(stdin, 'rb') as i, open(stdout, 'wb') as o, \
                    open(stderr, 'wb') as e:
                process = subprocess.Popen(
                    [*program.command(), *argv], cwd=cwd, env=env,
                    stdin=i, stdout=o, stderr=e)
            code, killed = batch.limit(process.pid, self.timeout)
            process.returncode = code
            out = output(code, stdout, stderr, killed)
        else:
            server = self.server(program)
            json.dump({'argv': argv, 'env': env, 'cwd': cwd, 'stdin': stdin,
                       'stdout': stdout, 'stderr': stderr,
                       'timeout': self.timeout}, server.stdin)
            server.stdin.write('\n')
            server.stdin.flush()
            code, killed = json.loads(server.stdout.readline())
            out = output(code, stdout, stderr, killed)
        if not case['root']:
            for part in ('stdout', 'stderr'):
                out[part] = out[part].replace(
                    folder.encode(), cases.CASE_DIR.encode())
        return out

    def server(self, program):
        if program.path not in self.servers:
            server = subprocess.Popen(
                [PYTHON, batch.__file__, program.path],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                env={'PATH': '/usr/bin:/bin', 'PYTHONHASHSEED': '0'})
            if server.stdout.readline() != 'ready\n':
                raise Unusable(f'{program.path} does not start')
            self.servers[program.path] = server
        return self.servers[program.path]

    def run_tty(self, program, argv, env, cwd, stdin):
        """The terminal stays open until everything has been read.

        macOS can drop output that nobody has read when the last program that
        has the terminal open ends. So the end is marked, not closed.
        """
        master, slave = pty.openpty()
        data = bytearray()

        def read():
            while not data.endswith(TTY_END):
                data.extend(os.read(master, 65536))

        reader = threading.Thread(target=read)
        reader.start()
        with open(stdin, 'rb') as i, tempfile.TemporaryFile() as e:
            try:
                process = subprocess.Popen(
                    [*program.command(), *argv], cwd=cwd, env=env,
                    stdin=i, stdout=slave, stderr=e)
                code, killed = batch.limit(process.pid, self.timeout)
                process.returncode = code
            finally:
                os.write(slave, TTY_END)
                reader.join()
                os.close(slave)
                os.close(master)
            e.seek(0)
            return {'exit': exit_code(code),
                    'stdout': bytes(data.removesuffix(TTY_END)),
                    'stderr': e.read(), 'error': 'hang' if killed else None}

    def close(self):
        for server in self.servers.values():
            server.stdin.close()
            server.wait()
            server.stdout.close()
        for db in self.caches.values():
            db.close()


def exit_code(code):
    return code & 255 if code >= 0 else code


def output(code, stdout, stderr, killed):
    with open(stdout, 'rb') as o, open(stderr, 'rb') as e:
        return {'exit': exit_code(code), 'stdout': o.read(),
                'stderr': e.read(), 'error': 'hang' if killed else None}


def has_traceback(out):
    return bool(TRACEBACK.search(out['stderr']))


def listing(case, folder):
    """Folder order affects output, and depends on the file system."""
    if not case['root'] and len(case['files']) < 2:
        return ''
    top = cases.base_folder(case, folder)
    found = hashlib.sha256()
    for where, dirs, names in os.walk(top):
        if '.git' in dirs:
            dirs.remove('.git')    # has no YAML, and git changes it
        found.update(repr((os.path.relpath(where, top), dirs,
                           names)).encode('utf-8', 'surrogateescape'))
        if case['root']:
            for name in names:
                found.update(file_hash(os.path.join(where, name)).encode())
    return found.hexdigest()


WORKER = None


def follow_parent():
    """Without this, workers stay forever if the main process is killed."""
    multiprocessing.parent_process().join()
    os._exit(1)


def start_worker(*args):
    global WORKER
    # Ctrl-C is for the main process, which then stops the workers.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    threading.Thread(target=follow_parent, daemon=True).start()
    WORKER = Worker(*args)


def run_chunk(chunk):
    done = []
    for case in chunk:
        outputs, new = WORKER.run(case)
        result = WORKER.judge(case, outputs) if WORKER.judge else outputs
        done.append((case['name'], result, new))
    return done


def chunks(selected):
    """Biggest cases first and alone, then small ones in groups."""
    def cost(case):
        return cases.size(case) * case.get('repeat', 1)

    group, total = [], 0
    for case in sorted(selected, key=cost, reverse=True):
        group.append(case)
        total += cost(case)
        if total > 50_000 or len(group) >= 50:
            yield group
            group, total = [], 0
    if group:
        yield group


def run_all(selected, programs, jobs, timeout=60, judge=None, stop=None):
    """Returns {case name: [output per program]}.

    With a judge, a function that can be pickled, the values are its results
    for (case, outputs) instead. If stop(result) is true, no more cases start.
    """
    results = {}
    if not selected:
        return results
    folder = os.path.realpath(tempfile.mkdtemp(prefix='yamlhound-'))
    remove_old(os.path.join(RESULTS, '*'))
    caches = {p.cache: open_cache(p.cache) for p in programs if p.cache}
    added = []
    pool = concurrent.futures.ProcessPoolExecutor(
        jobs, multiprocessing.get_context('spawn'), start_worker,
        (programs, folder, timeout, judge))
    try:
        waiting = [pool.submit(run_chunk, c) for c in chunks(selected)]
        for done in concurrent.futures.as_completed(waiting):
            for name, result, new in done.result():
                results[name] = result
                for path, key, out in new:
                    caches[path].execute(
                        'insert or replace into results values (?, ?)',
                        (key, zlib.compress(pickle.dumps(out), 1)))
                    added.append((path, key))
            for db in caches.values():
                db.commit()
            if stop and any(stop(r) for _, r, _ in done.result()):
                break
        for program in {p.path: p for p in programs}.values():
            if program.find_version() != program.version:
                for path, key in added:     # may be from either version
                    caches[path].execute(
                        'delete from results where key = ?', (key,))
                for db in caches.values():
                    db.commit()
                raise Unusable(f'{program.path} changed during the run')
    finally:
        pool.shutdown(cancel_futures=True)
        for db in caches.values():
            db.close()
        shutil.rmtree(folder, ignore_errors=True)
    return results
