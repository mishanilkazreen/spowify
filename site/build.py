"""Builds the website into a folder from site/ and docs/.

Usage: python site/build.py [--api target/doc] [--out target/site]
"""

import argparse
import re
import shutil
import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit

import markdown

ROOT = Path(__file__).resolve().parent.parent
SITE = ROOT / "site"
DOCS = [("guide", "User guide"), ("themes", "Custom themes"), ("architecture", "Architecture"), ("api", "Crate API")]

NAV = [
    ("guide.html", "Guide"),
    ("themes.html", "Themes"),
    ("architecture.html", "Developers"),
    ("api.html", "API"),
    ("https://github.com/mishanilkazreen/spowify", "GitHub"),
]

FOOTER = """<footer>
  <div>
    <p>Spowify is under the <a href="https://github.com/mishanilkazreen/spowify/blob/main/LICENSE">MIT License</a>,
      by <a href="https://github.com/mishanilkazreen">Mishanil</a>.</p>
    <p>Unofficial. Not made or endorsed by Spotify. Spotify is a trademark of Spotify AB.</p>
    <p>Figtree by Erik Kennedy (SIL OFL 1.1). Lyrics from <a href="https://lrclib.net">LRCLIB</a>.
      Screenshots use real song names with made-up lyrics. Some play counts are made up too.
      Covers belong to their artists and labels. <a href="credits.html">Picture credits</a></p>
  </div>
  <a class="badge" href="https://slint.dev"><img src="img/made-with-slint.png" alt="Made with Slint"></a>
</footer>"""


def top_bar(current):
    links = "".join(
        f'<a href="{href}"{" aria-current=page" if href == current else ""}>{label}</a>' for href, label in NAV
    )
    return f"""<header class="bar">
  <nav class="top" aria-label="Site">
    <a class="brand" href="index.html"><img src="icon.svg" alt="" width="32" height="32">Spowify</a>
    {links}
    <a class="get" data-asset="detected" href="https://github.com/mishanilkazreen/spowify/releases/latest">Download</a>
  </nav>
</header>"""


def page(current, title, body):
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<meta name="description" content="Spowify is a light, open-source desktop player for Spotify, written in Rust.">
<link rel="icon" href="icon.svg" type="image/svg+xml">
<link rel="stylesheet" href="style.css">
</head>
<body>
<a class="skip" href="#main">Skip to the content</a>
{top_bar(current)}
{body}
{FOOTER}
<script src="site.js"></script>
</body>
</html>
"""


def doc_page(name, title):
    source = (ROOT / "docs" / f"{name}.md").read_text(encoding="utf-8")
    html = markdown.markdown(source, extensions=["tables", "fenced_code", "toc"])
    html = re.sub(r'href="([a-z]+)\.md', r'href="\1.html', html)
    html = html.replace("<table>", '<div class="table"><table>').replace("</table>", "</table></div>")
    links = "".join(
        f'<a href="{other}.html"{" aria-current=page" if other == name else ""}>{label}</a>'
        for other, label in DOCS
    )
    body = f"""<div class="docs">
<aside aria-label="Documentation">{links}</aside>
<main id="main"><article>{html}</article></main>
</div>"""
    return page(f"{name}.html", f"{title} - Spowify", body)


class Links(HTMLParser):
    """Collects the links and IDs of a page, and images that have no description."""

    def __init__(self):
        super().__init__()
        self.targets, self.ids, self.undescribed = [], set(), []

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            self.ids.add(attrs["id"])
        if tag == "img" and "alt" not in attrs:
            self.undescribed.append(attrs.get("src"))
        for key in ("href", "src"):
            if attrs.get(key):
                self.targets.append(attrs[key])


def read_links(path):
    links = Links()
    links.feed(path.read_text(encoding="utf-8"))
    return links


def broken(out, check_api):
    """Returns what is wrong with the site's own pages."""
    problems = []
    for path in out.glob("*.html"):
        links = read_links(path)
        problems += [f"{path.name}: {src} has no alt text" for src in links.undescribed]
        for target in links.targets:
            parts = urlsplit(target)
            if parts.scheme or (parts.path.startswith("api/") and not check_api):
                continue
            file = path.parent / unquote(parts.path) if parts.path else path
            if not file.is_file():
                problems.append(f"{path.name}: {target} is missing")
            elif parts.fragment and file.suffix == ".html" and parts.fragment not in read_links(file).ids:
                problems.append(f"{path.name}: {target} has no such heading")
    return problems


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--api", type=Path, help="the folder that cargo doc wrote")
    args.add_argument("--out", type=Path, default=ROOT / "target" / "site")
    options = args.parse_args()
    out = options.out

    shutil.rmtree(out, ignore_errors=True)
    shutil.copytree(SITE / "img", out / "img")
    (out / "fonts").mkdir()
    for font in (ROOT / "crates" / "spowify" / "ui" / "fonts").iterdir():
        shutil.copy(font, out / "fonts")
    shutil.copy(ROOT / "assets" / "icon.svg", out)
    shutil.copy(SITE / "style.css", out)
    shutil.copy(SITE / "site.js", out)
    if options.api:
        shutil.copytree(options.api, out / "api", ignore=shutil.ignore_patterns(".lock"))

    landing = (SITE / "landing.html").read_text(encoding="utf-8")
    title = "Spowify - a light desktop player for Spotify"
    (out / "index.html").write_text(page("index.html", title, landing), encoding="utf-8")
    for name, label in DOCS:
        (out / f"{name}.html").write_text(doc_page(name, label), encoding="utf-8")

    credits = markdown.markdown((SITE / "art" / "CREDITS.md").read_text(encoding="utf-8"), extensions=["tables"])
    credits = credits.replace("<table>", '<div class="table"><table>').replace("</table>", "</table></div>")
    body = f'<main id="main" class="credits">{credits}</main>'
    (out / "credits.html").write_text(page("credits.html", "Picture credits - Spowify", body), encoding="utf-8")

    problems = broken(out, options.api is not None)
    for problem in problems:
        print(problem, file=sys.stderr)
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
