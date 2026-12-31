"""The regular expressions that rule options accept. REGEX.md defines them."""

MAX_REPEAT = 1000
MAX_DEPTH = 50
CLASS_ESCAPES = set('dDwWsS')
CHARACTER_ESCAPES = {'t': '\t', 'n': '\n', 'r': '\r', 'f': '\f', 'v': '\v'}

HEX_DIGITS = {'x': 2, 'u': 4}


class Unsupported(ValueError):
    pass


def is_supported(pattern):
    try:
        parse(pattern)
    except Unsupported:
        return False
    return True


def parse(pattern):
    """Returns nested tuples:

    ('any', [branch, ...])            a branch is a list of the items below
    ('repeat', item, least, most)     most is None if there is no limit
    ('char', c) ('dot',) ('start',) ('end',) ('boundary',)
    ('escape', letter)                one of d D w W s S
    ('set', negated, [('range', first, last) or ('escape', letter), ...])
    """
    return Parser(pattern).parse()


class Parser:
    def __init__(self, pattern):
        self.text = pattern
        self.at = 0

    def parse(self):
        tree = self.any(0)
        if self.at < len(self.text):
            raise Unsupported('unbalanced )')
        check_copies(tree, 1)
        return tree

    def peek(self, text):
        return self.text.startswith(text, self.at)

    def take(self):
        if self.at == len(self.text):
            raise Unsupported('unexpected end')
        self.at += 1
        return self.text[self.at-1]

    def any(self, depth):
        if depth > MAX_DEPTH:
            raise Unsupported('too many nested groups')
        branches = [[]]
        while self.at < len(self.text) and not self.peek(')'):
            if self.peek('|'):
                self.at += 1
                branches.append([])
            else:
                branches[-1].append(self.repeated(depth))
        return 'any', branches

    def repeated(self, depth):
        item = self.item(depth)
        quantifier = self.quantifier()
        if quantifier is None:
            return item
        if item[0] in ('start', 'end', 'boundary'):
            raise Unsupported('nothing to repeat')
        if self.peek('?'):
            self.at += 1            # as few as possible: same yes or no
        if self.peek('+') or self.quantifier() is not None:
            raise Unsupported('repeated twice')
        return ('repeat', item, *quantifier)

    def quantifier(self):
        """Moves past *, +, ? or {m,n}. None if there is none here."""
        for char, limits in ('*', (0, None)), ('+', (1, None)), ('?', (0, 1)):
            if self.peek(char):
                self.at += 1
                return limits
        if not self.peek('{'):
            return None
        end = self.text.find('}', self.at)
        least, comma, most = self.text[self.at+1:end].partition(',')
        if (end == -1 or not least + comma or
                set(least + most) - set('0123456789')):
            return None             # an ordinary {
        self.at = end + 1
        if len(least.lstrip('0')) > 4 or len(most.lstrip('0')) > 4:
            raise Unsupported('too many repeats')
        low = int(least or 0)
        high = int(most) if most else None if comma else low
        if high is not None and high < low:
            raise Unsupported('limits in the wrong order')
        return low, high

    def item(self, depth):
        before = self.at
        if self.quantifier() is not None:
            raise Unsupported('nothing to repeat')
        self.at = before
        char = self.take()
        if char == '(':
            if self.peek('?'):
                self.at += 1
                if self.take() != ':':
                    raise Unsupported('special group')
            tree = self.any(depth + 1)
            if self.take() != ')':
                raise Unsupported('unbalanced (')
            return tree
        if char == '[':
            return self.set()
        if char == '\\':
            for letter, kind in ('b', 'boundary'), ('A', 'start'):
                if self.peek(letter):
                    self.at += 1
                    return (kind,)
            return self.escape()
        return {'.': ('dot',), '^': ('start',), '$': ('end',)}.get(
            char, ('char', char))

    def escape(self):
        char = self.take()
        if char in CLASS_ESCAPES:
            return 'escape', char
        if char in CHARACTER_ESCAPES:
            return 'char', CHARACTER_ESCAPES[char]
        if char in HEX_DIGITS:
            digits = ''.join(self.take() for _ in range(HEX_DIGITS[char]))
            if set(digits) - set('0123456789abcdefABCDEF'):
                raise Unsupported('escape')
            return 'char', chr(int(digits, 16))
        if char.isascii() and not char.isalnum():
            return 'char', char
        raise Unsupported('escape')

    def set(self):
        negated = self.peek('^')
        self.at += negated
        members = []
        while not self.peek(']') or not members:
            first = self.member()
            if self.peek('-') and not self.text.startswith('-]', self.at):
                self.at += 1
                last = self.member()
                if (first[0] != 'char' or last[0] != 'char' or
                        first[1] > last[1]):
                    raise Unsupported('range')
                members.append(('range', first[1], last[1]))
            elif first[0] == 'char':
                members.append(('range', first[1], first[1]))
            else:
                members.append(first)
        self.at += 1
        return 'set', negated, members

    def member(self):
        char = self.take()
        return self.escape() if char == '\\' else ('char', char)


def check_copies(item, copies):
    """Limits what {m,n} expands to, counting nested ones together."""
    if item[0] == 'repeat':
        copies *= max(item[2], item[3] or 0, 1)
        if copies > MAX_REPEAT:
            raise Unsupported('too many repeats')
        check_copies(item[1], copies)
    elif item[0] == 'any':
        for branch in item[1]:
            for part in branch:
                check_copies(part, copies)
