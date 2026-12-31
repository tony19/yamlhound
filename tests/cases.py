"""The case format shared by extract.py, fuzz.py and run.py.

A case is a dict, stored as one line of JSON:

  name    unique, e.g. "suite/VJP3-01:default"
  files   {path: content}, relative to the case folder
  root    instead of files: an existing folder under .cache/, used read-only
  config  config text or None. Written to a file and passed with -c.
  args    command-line arguments
  env     extra environment variables
  stdin   content or None
  cwd     folder to run in, relative to the case folder
  tty     true if stdout is a terminal
  expect  what the source says should happen (only used by extract.py), or None

and only if they apply:

  repeat   how often to run a port, to expose races
  differs  why the behaviour spec lets the original give another result. The
           reference and the ports must still agree.

Content is {"t": text}, {"b": base64}, {"link": target} or {"dir": 1}, and can
have a "mode", the permissions as a number. The text CASE_DIR stands for the
absolute case folder in args, env and file content.
"""

import base64
import hashlib
import json
import os
import shutil

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CACHE = os.path.join(ROOT, '.cache')
CORPUS = os.path.realpath(os.path.join(CACHE, 'corpus'))
CASES = os.path.join(CACHE, 'cases')
CASE_DIR = '@@CASE@@'
# No extension, so no reasonable yaml-files pattern picks it up.
CONFIG_NAME = 'case-config'


def pack(data):
    if isinstance(data, str):
        data = data.encode('utf-8')
    try:
        return {'t': data.decode('utf-8')}
    except UnicodeDecodeError:
        return {'b': base64.b64encode(data).decode()}


def unpack(content):
    if 't' in content:
        return content['t'].encode('utf-8')
    return base64.b64decode(content['b'])


def make(name, files=None, config=None, args=(), env=None, stdin=None,
         cwd='.', tty=False, root=None, expect=None, **optional):
    unknown = set(optional) - {'repeat', 'differs'}
    if unknown:
        raise TypeError(f'unknown fields {unknown}')
    return {'name': name, 'files': files or {}, 'root': root,
            'config': config, 'args': list(args), 'env': env or {},
            'stdin': stdin, 'cwd': cwd, 'tty': tty, 'expect': expect,
            **optional}


def lint(name, data, config, args=('-f', 'parsable'), **extra):
    """A case that lints one file."""
    return make(name, {'in.yaml': pack(data)}, config,
                [*args, 'in.yaml'], **extra)


def main_input(case):
    """The (kind, key) of the input that shrinking and fuzzing change."""
    if case['stdin'] is not None:
        return 'stdin', None
    sizes = [(len(unpack(c)), p) for p, c in case['files'].items()
             if 't' in c or 'b' in c]
    return ('files', max(sizes)[1]) if sizes else (None, None)


def get_input(case):
    kind, key = main_input(case)
    if kind is None:
        return None
    return unpack(case['stdin'] if kind == 'stdin' else case['files'][key])


def with_input(case, data):
    kind, key = main_input(case)
    if kind == 'stdin':
        return {**case, 'stdin': pack(data)}
    return {**case, 'files': {**case['files'], key: pack(data)}}


def size(case):
    total = len(case['config'] or '') + sum(map(len, case['args']))
    if case['root']:
        total += 10 ** 7
    for content in [*case['files'].values(), case['stdin'] or {}]:
        total += len(content.get('t', content.get('b', '')))
    return total


def digest(case):
    """Hash of everything that can affect output, so not the name."""
    parts = {k: v for k, v in case.items() if k not in (
        'name', 'expect', 'repeat', 'differs')}
    return hashlib.sha256(
        json.dumps(parts, sort_keys=True).encode()).hexdigest()


def load(path):
    with open(path, encoding='ascii') as f:
        return [json.loads(line) for line in f]


def save(path, cases):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path + '.tmp', 'w', encoding='ascii') as f:
        for case in cases:
            f.write(json.dumps(case) + '\n')
    os.replace(path + '.tmp', path)


def base_folder(case, folder):
    if case['root']:
        return os.path.join(os.path.dirname(CORPUS), case['root'])
    return folder


def needs_permissions(case):
    """Root can read everything, so such a case means nothing to it."""
    return any('mode' in content for content in case['files'].values())


def materialize(case, folder):
    """Write the case to an empty folder. Returns (argv, env, cwd, stdin)."""
    base = base_folder(case, folder)

    def sub(text):
        return text.replace(CASE_DIR, base)

    os.makedirs(folder, exist_ok=True)
    for path, content in case['files'].items():
        path = os.path.join(folder, path)
        if 'dir' in content:
            os.makedirs(path, exist_ok=True)
            continue
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if 'link' in content:
            os.symlink(sub(content['link']), path)
            continue
        with open(path, 'wb') as f:
            f.write(unpack(content).replace(CASE_DIR.encode(), base.encode()))
    # Deepest first, because a locked folder also locks what is in it.
    for path in sorted(case['files'], reverse=True):
        if 'mode' in case['files'][path]:
            os.chmod(os.path.join(folder, path), case['files'][path]['mode'])
    argv = [sub(a) for a in case['args']]
    if case['config'] is not None:
        config = os.path.join(folder, CONFIG_NAME)
        with open(config, 'wb') as f:
            f.write(sub(case['config']).encode('utf-8'))
        argv = ['-c', config if case['root'] or case['cwd'] != '.'
                else CONFIG_NAME, *argv]
    # HOME is the case folder, because config discovery stops there. Without
    # that, a config file in a parent folder could change results.
    env = {'PATH': '/usr/bin:/bin', 'HOME': base, 'PYTHONHASHSEED': '0'}
    env.update((k, sub(v)) for k, v in case['env'].items())
    stdin = os.devnull
    if case['stdin'] is not None:
        stdin = folder + '.stdin'
        with open(stdin, 'wb') as f:
            f.write(unpack(case['stdin']))
    return argv, env, os.path.join(base, case['cwd']), stdin


def remove(folder, case=None):
    for path in sorted(case['files'] if case else ()):
        if 'mode' in case['files'][path]:
            os.chmod(os.path.join(folder, path), 0o700)
    shutil.rmtree(folder, ignore_errors=True)
    if os.path.exists(folder + '.stdin'):
        os.unlink(folder + '.stdin')
