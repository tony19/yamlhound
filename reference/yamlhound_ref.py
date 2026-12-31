"""The slow reference for yamlhound: yamllint and PyYAML, changed at run time.

Takes yamllint's arguments plus --compat, --no-compat and -j N. F1 to F15 and
section numbers refer to docs/specs/behaviour.md; choices that the spec leaves
open are in DECISIONS.md. Importing this file changes nothing. install() does.

How it is built:
- CompatLoader and FixedLoader subclass PyYAML's loader. Small changes inside
  long PyYAML methods are written as (old text, new text) pairs, applied to the
  installed source. A pair that doesn't match exactly is an error.
- yamllint's modules get a stand-in for `yaml` whose loaders are the active
  one. The config module gets PyYAML's own rules, so config files always follow
  compat rules, plus a limit on merge keys.
"""

import argparse
import codecs
import inspect
import locale
import math
import os
import re
import sys
import textwrap
import types
import warnings

import yaml
import yamllint.rules
from pathspec import GitIgnoreSpec
from yaml.scanner import ScannerError
from yamllint import cli, config, decoder, linter
from yamllint.config import YamlLintConfigError
from yamllint.rules import indentation, quoted_strings

import ref_regex

NAME, VERSION = 'yamlhound', '0.1.0'
BOM = '\ufeff'
BLANK = '\0 \t\r\n'
FLOW = ',[]{}'
UNACCEPTABLE = 'unacceptable character #x%04x: special characters are not allowed'


def patched(function, *changes):
    """A copy of function with (old, new, count) changes to its source."""
    source = textwrap.dedent(inspect.getsource(function))
    for old, new, count in changes:
        if source.count(old) != count:
            raise AssertionError(f'{function.__qualname__}: expected {count} '
                                 f'of {old!r}, found {source.count(old)}')
        source = source.replace(old, new)
    found = {}
    code = compile(source, f'<patched {function.__qualname__}>', 'exec')
    exec(code, function.__globals__, found)
    return found[function.__name__]


# PyYAML

NO_CRASH = ('chr(code)', 'self.character(code, start_mark)', 1)


class CompatLoader(yaml.BaseLoader):
    """PyYAML without its crash on "\\U00110000" (section 5)."""

    scan_flow_scalar_non_spaces = patched(
        yaml.scanner.Scanner.scan_flow_scalar_non_spaces,
        NO_CRASH)

    def character(self, code, start_mark):
        if code > 0x10ffff:
            raise ScannerError(
                'while scanning a double-quoted scalar', start_mark,
                'found escape sequence for a character above U+10FFFF',
                self.get_mark())
        return chr(code)


# Changes inside PyYAML's scanner methods. F4 is applied to all of them below.
SPACES = "while self.peek() == ' ':"
SPACES_TABS = "while self.peek() in ' \\t':"
NO_TAB, WITH_TAB = r"'\0 \r\n'", r"'\0 \t\r\n'"
NAME_LOOP = ("while '0' <= ch <= '9' or 'A' <= ch <= 'Z' or 'a' <= ch <= 'z'  \\\n"
             "            or ch in '-_':")
CHANGES = {
    'scan_flow_scalar_non_spaces': [NO_CRASH],
    'scan_plain': [(',?[]{}', ',[]{}', 1)],                             # F5
    'check_plain': [("(ch == '-' or (not self.flow_level and ch in '?:'))",
                     "ch in '-?:'", 1)],                                # F6
    'scan_anchor': [                                                    # F7
        (NAME_LOOP, 'while ch not in self.anchor_stops(indicator):', 1),
        ('    if not length:\n',
         "    if length and self.peek(length-1) == ':':\n"
         '        length -= 1\n'
         '        ch = self.peek(length)\n'
         '    if not length:\n', 1)],
    'scan_tag': [                                                       # F3, F8
        ("self.scan_tag_uri('tag', start_mark)\n        if self.peek() != '>'",
         "self.scan_tag_uri('verbatim tag', start_mark)\n"
         "        if self.peek() != '>'", 1),
        (r"elif ch in '\0 \t\r\n':", 'elif ch in self.tag_stops():', 1),
        (r"while ch not in '\0 \r\n':", 'while ch not in self.tag_stops():', 1),
        (r"if ch not in '\0 \r\n':",
         "if ch not in self.tag_ends():", 1)],
    'scan_tag_uri': [                                                   # F8, F9
        ("ch in '-;/?:@&=+$,_.!~*\\'()[]%'", 'ch in self.uri_marks(name)', 1)],
    'scan_tag_handle': [("if ch != ' ':", "if ch not in ' \\t':", 1)],  # F3
    'scan_tag_directive_handle': [
        ("if ch != ' ':", "if ch not in ' \\t':", 1)],                  # F3
    'scan_tag_directive_prefix': [(NO_TAB, WITH_TAB, 1)],               # F3
    'scan_tag_directive_value': [(SPACES, SPACES_TABS, 2)],             # F3
    'scan_yaml_directive_value': [(SPACES, SPACES_TABS, 1),             # F3
                                  (NO_TAB, WITH_TAB, 1)],
    'scan_directive_ignored_line': [(SPACES, SPACES_TABS, 1)],          # F3
    'scan_directive_name': [                                            # F3, F15
        (NAME_LOOP, 'while ch not in self.NAME_STOPS:', 1),
        (NO_TAB, WITH_TAB, 1)],
    'scan_block_scalar_indicators': [(NO_TAB, WITH_TAB, 1)],            # F3
    'scan_block_scalar_ignored_line': [(SPACES, SPACES_TABS, 1)],       # F3
    'scan_block_scalar': [                                              # F13
        ('max(min_indent, max_indent)',
         'self.block_indent(min_indent, max_indent)', 1),
        ("self.column == indent and self.peek() != '\\0'",
         'self.column == indent and not self.block_ends(indent)', 2)],
    'stale_possible_simple_keys': [                                     # F12
        ("if key.line != self.line  \\\n                or self.index-key.index > 1024:",
         'if not self.in_flow_mapping(level) and (key.line != self.line\n'
         '                or self.index-key.index > 1024):', 1)],
}


def fixed_methods():
    """PyYAML's methods with F4 and CHANGES applied."""
    methods = {}
    for owner in (yaml.reader.Reader, yaml.scanner.Scanner):
        for name, function in vars(owner).items():
            if not inspect.isfunction(function):
                continue
            changes = []
            count = inspect.getsource(function).count(r'\x85\u2028\u2029')
            if count:
                changes.append((r'\x85\u2028\u2029', '', count))        # F4
            changes += CHANGES.get(name, [])
            if changes:
                methods[name] = patched(function, *changes)
    return methods


class FixedLoader(type('FixedMethods', (CompatLoader,), fixed_methods())):
    """PyYAML with F1 to F15."""

    # F14: these are let in here, and forward() rejects them outside quotes.
    NON_PRINTABLE = re.compile(
        '[^\t\n\r\x20-\x7e\x7f-\xa0\xa1-\ud7ff\ue000-\ufffd'
        '\U00010000-\U0010ffff]')
    NAME_STOPS = BLANK + BOM
    ONLY_IN_QUOTES = re.compile('[\x7f-\x84\x86-\x9f]')
    # F10: a byte order mark, then only comments up to a document's edge.
    BOM_BEFORE_EDGE = re.compile(
        '\ufeff+(?:[ \t]*(?:#[^\r\n]*)?(?:\r\n|\r|\n)\ufeff*)*'
        '(?:[ \t]*(?:#[^\r\n]*)?\0|(?:---|\\.\\.\\.)[\0 \t\r\n])')

    def __init__(self, stream):
        self.last = None            # the newest token
        self.in_quotes = False
        self.flow_types = []        # '[' or '{' for each open collection
        self.ended_on = None        # the line of the latest '...'
        self.low_line = -1          # F12: see note_low_lines
        self.unindented = False     # F13: is the block scalar at column 0?
        super().__init__(stream)

    def forward(self, length=1):
        if not self.in_quotes:
            bad = self.ONLY_IN_QUOTES.search(self.buffer, self.pointer,
                                             self.pointer + length)
            if bad:
                super().forward(bad.start() - self.pointer)
                raise ScannerError(None, None, UNACCEPTABLE % ord(bad[0]),
                                   self.get_mark())
        super().forward(length)

    def scan_flow_scalar(self, style):
        self.in_quotes = True
        try:
            return super().scan_flow_scalar(style)
        finally:
            self.in_quotes = False

    def fetch_more_tokens(self):
        super().fetch_more_tokens()
        self.last = self.tokens[-1]
        self.note_low_lines(self.last)

    def scan_line_break(self):                                          # F4
        if self.peek() not in '\r\n':
            return ''
        self.forward(2 if self.prefix(2) == '\r\n' else 1)
        return '\n'

    # F1, F2, F10: space between tokens and inside plain scalars

    def only_spaces_before(self):
        start = self.pointer
        while start and self.buffer[start-1] == ' ':
            start -= 1
        return start == 0 or self.buffer[start-1] in '\r\n' + BOM

    def skippable_bom(self):
        if self.peek() != BOM or self.column:
            return False
        if self.last is None or isinstance(self.last, yaml.DocumentEndToken):
            return True
        return (not isinstance(self.last, yaml.DirectiveToken) and
                self.at_document_edge())

    def at_document_edge(self):
        """At '---' or '...', or a byte order mark that belongs to one."""
        if self.column:
            return False
        if self.prefix(3) in ('---', '...') and self.peek(3) in BLANK:
            return True
        return bool(not self.flow_level and
                    self.BOM_BEFORE_EDGE.match(self.buffer, self.pointer))

    def scan_to_next_token(self):
        if self.index == 0 and self.peek() == BOM:
            self.forward()
        after_block_scalar = (isinstance(self.last, yaml.ScalarToken) and
                              self.last.style in ('|', '>'))
        while True:
            tab = None
            while self.peek() in ' \t' or self.skippable_bom():
                if self.peek() == '\t':
                    if tab is None and self.only_spaces_before():
                        tab = self.get_mark()
                    if not self.flow_level:
                        self.allow_simple_key = False
                self.forward()
            if tab and (after_block_scalar or
                        self.peek() not in '#\0\r\n' and
                        tab.column <= self.indent):
                raise ScannerError(
                    'while scanning for the next token', None,
                    "found character '\\t' that cannot start any token", tab)
            if self.peek() == '#':
                after_block_scalar = False
                while self.peek() not in '\0\r\n':
                    self.forward()
            if not self.scan_line_break():
                if self.flow_level and self.column <= self.indent:
                    self.low_line = self.line
                self.drop_unindented_keys()
                return
            if not self.flow_level:
                self.allow_simple_key = True

    def scan_plain_spaces(self, indent, start_mark):
        length = 0
        while self.peek(length) in ' \t':
            length += 1
        spaces = self.prefix(length)
        self.forward(length)
        if not self.scan_line_break():
            return [spaces] if spaces else []
        self.allow_simple_key = True
        breaks = []
        while not self.at_document_edge():
            if self.peek() == ' ':
                self.forward()
            elif self.peek() == '\t':
                length = 1
                while self.peek(length) in ' \t':
                    length += 1
                if (self.peek(length) not in '\0\r\n' and
                        self.only_spaces_before() and self.column < indent):
                    # Not indented enough. scan_to_next_token reports it.
                    return breaks or [' ']
                self.forward(length)
                self.allow_simple_key = False
            elif self.scan_line_break():
                breaks.append('\n')
                self.allow_simple_key = True
            else:
                return breaks or [' ']
        return None

    # F6: ':' and '?' inside flow collections

    def check_key(self):
        return self.peek(1) in BLANK + (FLOW if self.flow_level else '')

    def check_value(self):
        if not self.flow_level:
            return self.peek(1) in BLANK
        return (self.peek(1) in BLANK + FLOW or
                isinstance(self.last, (yaml.AliasToken,
                                       yaml.FlowSequenceEndToken,
                                       yaml.FlowMappingEndToken)) or
                isinstance(self.last, yaml.ScalarToken) and
                self.last.style in ('"', "'"))

    # F7, F8, F9: characters in anchors and tags

    def anchor_stops(self, indicator):
        in_flow_alias = indicator == '*' and self.flow_level
        return self.NAME_STOPS + FLOW + (':' if in_flow_alias else '')

    def tag_ends(self):
        return BLANK + (',]}' if self.flow_level else '')

    def tag_stops(self):
        return BLANK + (FLOW if self.flow_level else '')

    def uri_marks(self, name):
        marks = "-;/?:@&=+$,_.!~*'()[]%#"
        if name == 'tag' and self.flow_level:
            marks = ''.join(c for c in marks if c not in FLOW)
        return marks

    # F12: which kind of collection a possible key is in

    def fetch_flow_collection_start(self, token_class):
        self.flow_types.append(self.peek())
        super().fetch_flow_collection_start(token_class)

    def fetch_flow_collection_end(self, token_class):
        super().fetch_flow_collection_end(token_class)
        del self.flow_types[-1:]

    def in_flow_mapping(self, level):
        return (0 < level <= len(self.flow_types) and
                self.flow_types[level-1] == '{')

    def note_low_lines(self, token):
        """Remember the last line in a flow collection that isn't indented
        more than the enclosing block. scan_to_next_token does it for lines
        that start with a token, and this for lines inside a scalar."""
        if not self.flow_level or not isinstance(token, yaml.ScalarToken):
            return
        text = self.buffer[token.start_mark.pointer:token.end_mark.pointer]
        for number, line in enumerate(re.split('\r\n|\r|\n', text)):
            if (number and line.strip(' \t') and
                    len(line) - len(line.lstrip(' ')) <= self.indent):
                self.low_line = token.start_mark.line + number

    def drop_unindented_keys(self):
        """The keys that F12 newly allows can't have such a line.

        PyYAML never accepted these keys, so being strict breaks no file.
        """
        for level, key in list(self.possible_simple_keys.items()):
            if (self.in_flow_mapping(level) and self.low_line >= key.line and
                    (key.line != self.line or self.index - key.index > 1024)):
                del self.possible_simple_keys[level]

    # F13: a block scalar at the top level may have no indentation

    def block_indent(self, min_indent, max_indent):
        if self.indent == -1 and max_indent == 0:
            self.unindented = True
            return 0
        return max(min_indent, max_indent)

    def scan_block_scalar(self, style):
        self.unindented = False
        token = super().scan_block_scalar(style)
        token.unindented = self.unindented
        return token

    def block_ends(self, indent):
        return self.peek() == '\0' or indent == 0 and self.at_document_edge()

    # F11: documents without '---'

    def parse_implicit_document_start(self):
        if self.check_token(yaml.DocumentEndToken):
            return self.parse_document_start()
        return super().parse_implicit_document_start()

    def parse_document_end(self):
        event = super().parse_document_end()
        self.ended_on = event.end_mark.line if event.explicit else None
        return event

    def parse_document_start(self):
        while self.check_token(yaml.DocumentEndToken):
            self.ended_on = self.get_token().end_mark.line
        if (self.ended_on is not None and
                not self.check_token(yaml.DirectiveToken,
                                     yaml.DocumentStartToken,
                                     yaml.StreamEndToken) and
                self.peek_token().start_mark.line != self.ended_on):
            return super().parse_implicit_document_start()
        return super().parse_document_start()


# yamllint

class Active:
    """The loader for the file being linted. The mode picks it at first."""
    compat = False
    loader = CompatLoader

    @classmethod
    def start_file(cls):
        cls.loader = CompatLoader if cls.compat else FixedLoader

    @classmethod
    def fixed(cls):
        return cls.loader is FixedLoader


class YamlStandIn:
    BaseLoader = SafeLoader = property(lambda self: Active.loader)

    def __getattr__(self, name):
        return getattr(yaml, name)


class BadCharacter(Exception):
    """The file gets one problem and no other checks (section 5)."""


def syntax_problem(line, column, text):
    problem = linter.LintProblem(line, column, f'syntax error: {text} (syntax)')
    problem.level = 'error'
    return problem


def position(before):
    """Line and column of what follows this text, as the loader counts."""
    breaks = '\r\n|\r|\n' + ('' if Active.fixed() else '|\x85|\u2028|\u2029')
    lines = re.split(breaks, before)
    return len(lines), len(lines[-1].replace(BOM, '')) + 1


def check_syntax(buffer, loader):
    Active.loader = loader
    try:
        problem = ORIGINAL['get_syntax_error'](buffer)
    except yaml.reader.ReaderError as e:
        raise BadCharacter(syntax_problem(*position(buffer[:e.position]),
                                          UNACCEPTABLE % e.character)) from e
    if problem and 'unacceptable character #x' in problem.desc:
        raise BadCharacter(problem)
    return problem


def get_syntax_error(buffer):
    """Also makes sure that no file fails only because of a fix (policy 2)."""
    problem = check_syntax(buffer, Active.loader)
    if problem and Active.fixed():
        try:
            if check_syntax(buffer, CompatLoader) is None:
                return None         # and the loader stays CompatLoader
        except BadCharacter:
            pass
        Active.loader = FixedLoader
    return problem


def encoding_name(error):
    """UTF-8, UTF-16 or UTF-32, from a UnicodeDecodeError."""
    return error.encoding[:6].upper().rstrip('-')


def lint_buffer(buffer, conf, filepath):
    Active.start_file()
    try:
        if isinstance(buffer, bytes):
            buffer = decoder.auto_decode(buffer)
        yield from ORIGINAL['_run'](buffer, conf, filepath)
    except UnicodeDecodeError as e:
        before = e.object[:e.start].decode(e.encoding, 'ignore')
        if e.encoding.startswith(('utf-16', 'utf-32')):
            before = before.removeprefix(BOM)
        first, line_break, _ = before.partition('\n')
        if line_break and re.match(r'^#\s*yamllint disable-file\s*$', first):
            return
        yield syntax_problem(*position(before),
                             f'file is not valid {encoding_name(e)}')
    except BadCharacter as e:
        yield e.args[0]


def without_crashes(check):
    """A rule that crashes reports nothing for that token (section 5)."""
    def safe_check(*args):
        try:
            return list(check(*args))
        except Exception:
            return []
    return safe_check


def tab_indented(token):
    """Is it first on its line, after white space with a tab? (section 4)"""
    buffer, start = token.start_mark.buffer, token.start_mark.pointer
    end = start
    while start and buffer[start-1] in ' \t':
        start -= 1
    return ('\t' in buffer[start:end] and
            (start == 0 or buffer[start-1] in '\r\n' + BOM))


def quotes_are_needed(token, is_inside_a_flow):
    if Active.fixed() and set(token.value) & set('\t\x85\u2028\u2029' + BOM):
        return True
    return ORIGINAL['_quotes_are_needed'](token, is_inside_a_flow)


# Config and command line

# In lower case, with - read as _. Python knows all of them.
ENCODINGS = {'utf_8', 'utf8', 'utf_8_sig',
             'utf_16', 'utf16', 'utf_16_le', 'utf_16le', 'utf_16_be', 'utf_16be',
             'utf_32', 'utf32', 'utf_32_le', 'utf_32le', 'utf_32_be', 'utf_32be'}


# What the original can load is limited by Python's stack, at about these.
MAX_NESTED = 490
MAX_EXTENDS = 489
MAX_MERGE_DEPTH = 490
NOT_A_STRING = '%s names should be strings'


class FilePatterns(GitIgnoreSpec):
    @classmethod
    def from_lines(cls, lines):
        lines = list(lines)
        for line in lines:
            try:
                super().from_lines([line])
            except Exception as e:
                raise YamlLintConfigError(
                    f'invalid config: invalid file pattern "{line}"') from e
        return super().from_lines(lines)


class MergedTooDeeply(Exception):
    pass


class ConfigLoader(yaml.SafeLoader):
    """What yaml.safe_load uses, with a limit on merge keys."""

    def __init__(self, stream):
        super().__init__(stream)
        self.merge_depths = {}

    def flatten_mapping(self, node):
        if self.merge_depth(node) > MAX_MERGE_DEPTH:
            raise MergedTooDeeply
        super().flatten_mapping(node)

    def merge_depth(self, node):
        """0 without <<, else 1 more than the deepest mapping it merges.

        Infinite if it merges itself. Not recursive, because of the stack.
        Found before anything is merged, which removes the <<.
        """
        depths = self.merge_depths
        waiting = [node]
        while waiting:
            current = waiting[-1]
            if current not in depths:
                depths[current] = None              # waiting for the others
                waiting += [m for m in merged_by(current) if m not in depths]
                continue
            waiting.pop()
            if depths[current] is None:
                depths[current] = max((
                    1 + (math.inf if depths[m] is None else depths[m])
                    for m in merged_by(current)), default=int(bool(merge_keys(current))))
        return depths[node]


def merge_keys(node):
    return [(key, value) for key, value in node.value
            if key.tag == 'tag:yaml.org,2002:merge']


def merged_by(node):
    """The mappings that PyYAML merges into this one."""
    # Of keys with the same text, the last one counts.
    values = {str(key.value): value for key, value in merge_keys(node)}.values()
    found = []
    for value in values:
        found += value.value if isinstance(value, yaml.SequenceNode) else [value]
    return [n for n in found if isinstance(n, yaml.MappingNode)]


class Config(config.YamlLintConfig):
    compat = None
    extends = 0         # how many files deep the one being read is

    def __init__(self, content=None, file=None):
        Config.extends += 1
        if Config.extends > MAX_EXTENDS + 1:
            raise YamlLintConfigError('invalid config: too many extends')
        super().__init__(content, file)
        Config.extends -= 1

    def extend(self, base_config):
        super().extend(base_config)
        self.compat = base_config.compat

    def parse(self, raw_content):
        check_nesting(raw_content)
        super().parse(raw_content)
        conf = load_yaml(raw_content)
        if 'compat' in conf:
            if not isinstance(conf['compat'], bool):
                raise YamlLintConfigError(
                    'invalid config: compat should be true or false')
            self.compat = conf['compat']

    def validate(self):
        super().validate()
        for rule, option in (('quoted-strings', 'extra-required'),
                             ('quoted-strings', 'extra-allowed'),
                             ('key-ordering', 'ignored-keys')):
            for pattern in (self.rules.get(rule) or {}).get(option, []):
                if not ref_regex.is_supported(pattern):
                    raise YamlLintConfigError(
                        f'invalid config: option "{option}" of "{rule}": '
                        f'unsupported regular expression "{pattern}"')


def load_yaml(text):
    return yaml.load(text, Loader=ConfigLoader)


def check_nesting(raw_content):
    depth = 0
    try:
        for event in yaml.parse(raw_content, Loader=yaml.SafeLoader):
            if isinstance(event, yaml.CollectionStartEvent):
                depth += 1
            elif isinstance(event, yaml.CollectionEndEvent):
                depth -= 1
            if depth > MAX_NESTED + 1:
                raise YamlLintConfigError('invalid config: nested too deeply')
    except yaml.YAMLError:
        pass                        # the real parse reports it


def get_rule(name):
    if not isinstance(name, str):
        raise ValueError(NOT_A_STRING % 'rule')
    return ORIGINAL['get_rule'](name)


def validate_rule_conf(rule, conf):
    if isinstance(conf, dict) and not all(isinstance(k, str) for k in conf):
        raise YamlLintConfigError('invalid config: ' + NOT_A_STRING % 'option')
    return ORIGINAL['validate_rule_conf'](rule, conf)


def get_extended_config_file(name):
    if not isinstance(name, str):
        raise YamlLintConfigError('invalid config: extends should be a string')
    return ORIGINAL['get_extended_config_file'](name)


def config_message(error):
    """Text without Python's own wording, so that ports can print the same."""
    cause = error
    if isinstance(error, YamlLintConfigError):
        cause = error.__cause__
        if (cause is None or isinstance(cause, OSError) or
                str(cause).startswith('no such rule: ') or
                str(cause) == NOT_A_STRING % 'rule' or
                'invalid file pattern' in str(error)):
            return str(error)
    if (isinstance(cause, yaml.MarkedYAMLError) and
            not cause.problem.startswith('failed to ')):        # base64
        mark = cause.problem_mark
        text = (f'syntax error at {mark.line + 1}:{mark.column + 1}: '
                f'{cause.problem}')
    elif isinstance(cause, yaml.reader.ReaderError):
        text = f'unacceptable character #x{cause.character:04x}'
    elif isinstance(cause, UnicodeDecodeError):
        text = f'file is not valid {encoding_name(cause)}'
    elif isinstance(cause, OSError):
        text = str(cause)
    elif isinstance(cause, MergedTooDeeply):
        text = 'merged too deeply'
    else:
        text = 'a value is not valid'
    return f'invalid config: {text}'


def is_user_config(path):
    """Is there a config for the user? Only called if there is no other."""
    name = os.environ.get('YAMLLINT_CONFIG_FILE', '').partition('/')[0]
    if name.startswith('~') and name != '~':
        check_encoding_name()
        raise YamlLintConfigError(
            f'{name} in YAMLLINT_CONFIG_FILE is not supported')
    return os.path.isfile(path)


def check_encoding_name():
    encoding = os.environ.get('YAMLLINT_FILE_ENCODING')
    if encoding is not None:
        if encoding.lower().replace('-', '_') not in ENCODINGS:
            raise YamlLintConfigError(
                f'unsupported YAMLLINT_FILE_ENCODING "{encoding}"')
        print('YAMLLINT_FILE_ENCODING is meant for temporary workarounds',
              file=sys.stderr)


def load_config(*args, **kwargs):
    """What the command line calls. Every failure becomes a config error."""
    check_encoding_name()
    Config.extends = 0
    limit = sys.getrecursionlimit()
    sys.setrecursionlimit(20000)    # so that only the limits above count
    try:
        conf = Config(*args, **kwargs)
    except Exception as e:
        raise YamlLintConfigError(config_message(e)) from e
    finally:
        sys.setrecursionlimit(limit)
    if (conf.locale not in (None, 'C', 'POSIX') and
            conf.rules.get('key-ordering', False) is not False):
        raise YamlLintConfigError(
            f'invalid config: unsupported locale "{conf.locale}"')
    conf.locale = None              # so that the original leaves it alone
    choice = ArgumentParser.compat
    Active.compat = bool(conf.compat if choice is None else choice)
    # Python refuses numbers over 4,300 digits. Configs keep that limit.
    sys.set_int_max_str_digits(0)
    return conf


def jobs(text):
    if not re.fullmatch('[0-9]+', text) or not text.strip('0'):
        raise argparse.ArgumentTypeError('expected a whole number above 0')
    return text


class ArgumentParser(argparse.ArgumentParser):
    compat = None
    added = ()

    def __init__(self, **kwargs):
        # The same text whatever the terminal, and without guesses.
        super().__init__(
            **kwargs, color=False, suggest_on_error=False,
            formatter_class=lambda prog: argparse.HelpFormatter(prog, width=78))

    def parse_args(self, args=None, namespace=None):
        self.added = (
            self.add_argument('--compat', action='store_true', default=None,
                              help="keep PyYAML's scanning quirks"),
            self.add_argument('--no-compat', action='store_false',
                              dest='compat', default=None,
                              help='fix them, whatever the config says'),
            self.add_argument('-j', dest='jobs', type=jobs, metavar='N',
                              help='number of files to lint at once'))
        args = super().parse_args(args, namespace)
        ArgumentParser.compat = args.compat
        return args

    def _get_option_tuples(self, option_string):
        """Shortened options that worked before keep their meaning."""
        found = super()._get_option_tuples(option_string)
        return [f for f in found if f[0] not in self.added] or found


def encode_surrogates(error):
    """Lone surrogates, which come from escapes, can't be printed."""
    out = b''
    for char in error.object[error.start:error.end]:
        code = ord(char)
        if 0xdc80 <= code <= 0xdcff:    # what Python does already
            out += bytes([code - 0xdc00])
        else:
            out += b'\\u%04x' % code
    return out, error.end


def print_in_order(*values, file=None):
    """For the command line: stdout comes first, and so do its errors."""
    if file is sys.stderr and sys.stdout:
        sys.stdout.flush()
    print(*values, file=file)


ORIGINAL = {}


def install():
    """Change the imported yamllint. Safe to call again."""
    if ORIGINAL:
        return
    ORIGINAL.update({
        '_run': linter._run,
        'get_syntax_error': linter.get_syntax_error,
        '_quotes_are_needed': quoted_strings._quotes_are_needed,
        'get_extended_config_file': config.get_extended_config_file,
        'validate_rule_conf': config.validate_rule_conf,
        'get_rule': yamllint.rules.get})
    codecs.register_error('yamlhound', encode_surrogates)

    stand_in = YamlStandIn()
    from yamllint import parser
    from yamllint.rules import line_length
    for module in (linter, parser, line_length, quoted_strings):
        module.yaml = stand_in
    linter._run = lint_buffer
    linter.get_syntax_error = get_syntax_error
    quoted_strings._quotes_are_needed = quotes_are_needed

    indentation.tab_indented = tab_indented
    learn = "            context['spaces'] = next.start_mark.column - base_indent\n"
    indentation._check = patched(indentation._check, (
        learn, '            if tab_indented(next):\n'
        '                return next.start_mark.column\n' + learn, 1))
    plain = '        if token.plain:\n'
    indentation.check_scalar_indentation = patched(
        indentation.check_scalar_indentation, (
            plain, "        if getattr(token, 'unindented', False):\n"
            '            return 0\n' + plain, 1))
    for rule in yamllint.rules._RULES.values():
        rule.check = without_crashes(rule.check)

    config.YamlLintConfig = Config
    config.yaml = types.SimpleNamespace(safe_load=load_yaml)
    config.GitIgnoreSpec = FilePatterns
    config.get_extended_config_file = get_extended_config_file
    config.validate_rule_conf = validate_rule_conf
    yamllint.rules.get = get_rule
    cli.APP_NAME, cli.APP_VERSION = NAME, VERSION
    cli.APP_DESCRIPTION = cli.APP_DESCRIPTION.replace('yamllint', NAME)
    cli.YamlLintConfig = load_config
    cli.print = print_in_order
    cli.is_user_config = is_user_config
    cli.run = patched(cli.run, ('os.path.isfile(user_global_config)',
                                'is_user_config(user_global_config)', 1))
    names = {**vars(argparse), 'ArgumentParser': ArgumentParser}
    cli.argparse = types.SimpleNamespace(**names)


def main(argv=None):
    install()
    ArgumentParser.compat = None
    warnings.simplefilter('ignore')     # Python's own, about regex and codecs
    if sys.stdout is None:              # closed: print() does nothing
        cli.run(argv)
    sys.stdout.reconfigure(errors='yamlhound')
    try:
        try:
            cli.run(argv)
        finally:
            sys.stdout.flush()
    except BrokenPipeError:
        raise
    except OSError as e:
        print(e, file=sys.stderr)
        # What is left can't be written, and Python would try at exit.
        os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())
        sys.exit(255)


if __name__ == '__main__':
    # Through the import, so that running this file twice in one process, as
    # tests/batch.py does, installs only once.
    import yamlhound_ref
    yamlhound_ref.main()
