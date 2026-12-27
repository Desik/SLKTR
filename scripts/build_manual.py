"""Turn the chapters in docs/ into one web page that works without the internet.

Usage: python scripts/build_manual.py OUTPUT.html

The packaging scripts put the page in every download as Manual.html. The website shows the same
chapters. Only the Markdown that the chapters use is supported: anything else stops the build, and
so does a broken link or a missing picture. Needs only the Python standard library.

docs/reviewed-for.txt holds the version the manual was last checked for. On the build servers, a
different version stops the release. On your own computer it is only a warning.
"""
import base64
import html
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / 'docs'
ITEM = re.compile(r'(\d+\.|[-*]) +')
STYLE = '''
:root { color-scheme: light dark; --back: #f3ecd8; --ink: #191a16; --soft: #5b5747; --line: #cfc5a8; --box: #e8dfc4; --link: #b3361b; }
@media (prefers-color-scheme: dark) {
  :root { --back: #141611; --ink: #f6eccf; --soft: #b9b196; --line: #3a3c33; --box: #22241d; --link: #ffc742; }
}
* { box-sizing: border-box; }
html { scroll-padding-top: 1rem; }
body { margin: 0; background: var(--back); color: var(--ink); font: 17px/1.6 system-ui, sans-serif; }
.page { display: grid; grid-template-columns: 17rem minmax(0, 46rem); gap: 3rem; max-width: 72rem; margin: auto; padding: 0 1.25rem; }
nav { position: sticky; top: 0; max-height: 100vh; overflow: auto; padding: 2rem 0; font-size: .95rem; }
nav strong { font-size: 1.3rem; }
nav ol { padding-left: 1.4rem; }
nav a { color: inherit; text-decoration: none; }
nav a:hover { text-decoration: underline; }
article { padding: 2rem 0 3rem; border-bottom: 3px solid; }
h1, h2, h3, h4 { line-height: 1.2; }
h1 { font-size: 2.3rem; margin: 0 0 1rem; }
h2 { margin-top: 2.6rem; padding-top: .7rem; border-top: 4px solid #f54a26; }
a { color: var(--link); }
img { display: block; max-width: 100%; height: auto; }
code { overflow-wrap: anywhere; padding: .1em .35em; background: var(--box); font: .88em ui-monospace, Consolas, monospace; }
pre { overflow-x: auto; padding: 1rem; background: var(--box); line-height: 1.4; }
pre code { overflow-wrap: normal; padding: 0; background: none; }
blockquote { margin: 1.2rem 0; padding: .1rem 1.1rem; border: 2px solid var(--line); background: var(--box); }
.table { overflow-x: auto; }
table { border-collapse: collapse; }
th, td { padding: .5rem 1rem .5rem 0; border-bottom: 1px solid var(--line); text-align: left; vertical-align: top; }
footer { padding: 1.5rem 0 3rem; color: var(--soft); }
@media (max-width: 860px) { .page { display: block; } nav { position: static; max-height: none; } }
@media print { nav { display: none; } .page { display: block; } article { break-after: page; border: 0; } }
'''


def slug(text):
    """The same heading addresses as GitHub and the website."""
    text = re.sub(r'\[([^]]*)]\([^)]*\)', r'\1', text).replace('`', '').replace('*', '')
    return re.sub(r'[^\w\- ]', '', text.strip().lower()).replace(' ', '-')


class Chapter:
    def __init__(self, path):
        self.name = path.stem
        text = path.read_text(encoding='utf8')
        head, body = re.match(r'---\n(.*?)\n---\n(.*)', text, re.S).groups()
        self.title = re.search(r'^title: (.+)$', head, re.M)[1]
        self.order = int(re.search(r'^order: (\d+)$', head, re.M)[1])
        self.ids = {self.name}
        self.links = []
        self.html = self.blocks(body.strip('\n').split('\n'))

    def fail(self, message):
        sys.exit(f'docs/{self.name}.md: {message}')

    def link(self, match):
        label, target = match.groups()
        page, _, anchor = target.partition('#')
        if re.match(r'https?:', target):
            return f'<a href="{target}">{label}</a>'
        if page and not page.endswith('.md'):
            self.fail(f'unsupported link: {target}')
        page = page.removesuffix('.md') or self.name
        address = f'{page}--{anchor}' if anchor else page
        self.links.append(address)
        return f'<a href="#{address}">{label}</a>'

    def inline(self, text):
        # Code comes out first, so nothing inside it is read as Markdown.
        kept = []

        def keep(value):
            kept.append(value)
            return f'\0{len(kept) - 1}\0'

        text = re.sub(r'(`+)(.+?)\1', lambda m: keep(f'<code>{html.escape(m[2].strip(), quote=False)}</code>'), text)
        text = re.sub(r'\\([\\`*_|\[\]#<>-])', lambda m: keep(html.escape(m[1])), text)
        text = html.escape(text, quote=False)
        text = re.sub(r'\[([^]]+)]\(([^)\s]+)\)', self.link, text)
        text = re.sub(r'\*\*(.+?)\*\*', r'<strong>\1</strong>', text)
        text = re.sub(r'\*(.+?)\*', r'<em>\1</em>', text)
        if '**' in text or '](' in text or '`' in text:
            self.fail(f'cannot read this text: {text}')
        while '\0' in text:
            text = re.sub(r'\0(\d+)\0', lambda m: kept[int(m[1])], text)
        return text

    def picture(self, alt, target):
        path = DOCS / target
        if path.suffix != '.webp' or not path.is_file():
            self.fail(f'missing picture: {target}')
        data = base64.b64encode(path.read_bytes()).decode()
        return f'<img alt="{html.escape(alt)}" src="data:image/webp;base64,{data}">'

    def table(self, lines):
        rows = [[self.inline(cell.strip().replace('\\|', '|')) for cell in re.split(r'(?<!\\)\|', line.strip()[1:-1])]
                for line in lines]
        if len({len(row) for row in rows}) != 1:
            self.fail(f'a table row has the wrong number of cells: {lines[0]}')
        head = ''.join(f'<th>{cell}</th>' for cell in rows[0])
        body = ''.join('<tr>' + ''.join(f'<td>{cell}</td>' for cell in row) + '</tr>' for row in rows[2:])
        return f'<div class="table"><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>'

    def items(self, lines):
        """One list. Lines indented to an item's text belong to that item."""
        number = lines[0][0].isdigit()
        items, loose, i = [], False, 0
        while i < len(lines):
            width = ITEM.match(lines[i]).end()
            item = [lines[i][width:]]
            i += 1
            while i < len(lines) and not ITEM.match(lines[i]):
                if lines[i].strip() and not lines[i].startswith(' ' * width):
                    self.fail(f'check the indentation: {lines[i]}')
                item.append(lines[i][width:])
                i += 1
            while not item[-1].strip():
                item.pop()
            loose = loose or '' in item
            items.append(item)
        # A list with blank lines inside an item keeps its paragraphs.
        parts = [self.blocks(item, tight=not loose) for item in items]
        tag, start = ('ol', int(lines[0].split('.')[0])) if number else ('ul', 1)
        first = f' start="{start}"' if start != 1 else ''
        return f'<{tag}{first}>' + ''.join(f'<li>{part}</li>' for part in parts) + f'</{tag}>'

    def blocks(self, lines, tight=False):
        out, i = [], 0

        def take(test):
            nonlocal i
            start = i
            while i < len(lines) and test(lines[i]):
                i += 1
            return lines[start:i]

        while i < len(lines):
            line = lines[i]
            if not line.strip():
                i += 1
            elif line.startswith('```'):
                i += 1
                code = take(lambda text: not text.startswith('```'))
                if i == len(lines):
                    self.fail('a code block has no end')
                i += 1
                out.append(f'<pre><code>{html.escape(chr(10).join(code), quote=False)}</code></pre>')
            elif heading := re.match(r'(#{1,4}) (.+)', line):
                level, text = len(heading[1]), heading[2]
                address = self.name if level == 1 else f'{self.name}--{slug(text)}'
                if level > 1 and address in self.ids:
                    self.fail(f'two headings have the same address: {text}')
                self.ids.add(address)
                out.append(f'<h{level} id="{address}">{self.inline(text)}</h{level}>')
                i += 1
            elif picture := re.fullmatch(r'!\[([^]]*)]\(([^)]+)\)', line):
                out.append(self.picture(*picture.groups()))
                i += 1
            elif line.startswith('|'):
                out.append(self.table(take(lambda text: text.startswith('|'))))
            elif line.startswith('>'):
                quote = take(lambda text: text.startswith('>'))
                out.append(f'<blockquote>{self.blocks([re.sub("^> ?", "", text) for text in quote])}</blockquote>')
            elif ITEM.match(line):
                number = line[0].isdigit()
                start = i
                while i < len(lines):
                    item = ITEM.match(lines[i])
                    if item and lines[i][0].isdigit() == number or not lines[i].strip() or lines[i].startswith('  '):
                        i += 1
                    else:
                        break
                group = lines[start:i]
                while not group[-1].strip():
                    group.pop()
                out.append(self.items(group))
            elif re.match(r'<|!\[|#|\t| {4}|---$|\*\*\*$', line):
                self.fail(f'unsupported Markdown: {line}')
            else:
                text = self.inline(' '.join(part.strip() for part in take(
                    lambda text: text.strip() and not re.match(r'```|#{1,4} |\||>|!\[', text) and not ITEM.match(text))))
                out.append(text if tight else f'<p>{text}</p>')
        return '\n'.join(out)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    version = re.search(r'^version = "([^"]+)"', (ROOT / 'Cargo.toml').read_text(encoding='utf8'), re.M)[1]
    reviewed = (DOCS / 'reviewed-for.txt').read_text(encoding='utf8').strip()
    if reviewed != version:
        problem = f'The manual was last checked for {reviewed}, not {version}. Update docs/, then write {version} in docs/reviewed-for.txt.'
        if os.environ.get('CI'):
            sys.exit(problem)
        print(f'WARNING: {problem}', file=sys.stderr)
    chapters = sorted((Chapter(path) for path in DOCS.glob('*.md')), key=lambda chapter: chapter.order)
    if not chapters or len({chapter.order for chapter in chapters}) != len(chapters):
        sys.exit('Each chapter in docs/ needs its own order number')
    ids = set().union(*(chapter.ids for chapter in chapters))
    for chapter in chapters:
        for address in chapter.links:
            if address not in ids:
                chapter.fail(f'broken link: {address.replace("--", ".md#")}')
    contents = ''.join(f'<li><a href="#{chapter.name}">{html.escape(chapter.title)}</a></li>' for chapter in chapters)
    articles = '\n'.join(f'<article>\n{chapter.html}\n</article>' for chapter in chapters)
    page = f'''<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>SLKTR {version} Manual</title>
<style>{STYLE}</style>
<div class="page">
<nav aria-label="Chapters"><strong>SLKTR {version}</strong><p>To search, press Ctrl + F, or Cmd + F on a Mac.</p><ol>{contents}</ol></nav>
<main>
{articles}
<footer>This manual works without the internet. The newest version is at <a href="https://slktr.app/docs/">slktr.app/docs</a>.</footer>
</main>
</div>
</html>
'''
    output = Path(sys.argv[1])
    output.write_text(page, encoding='utf8', newline='\n')
    print(f'{output}: {len(chapters)} chapters, {output.stat().st_size // 1024} KB')


if __name__ == '__main__':
    main()
