#!/usr/bin/env python3
"""Fixture site with paginated tables of contents (for pagination tests)."""
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlparse, parse_qs

PAGE_SIZE = 40
TOTAL = 120
TOTAL_PAGES = (TOTAL + PAGE_SIZE - 1) // PAGE_SIZE


def chapter_links(kind, page):
    start = (page - 1) * PAGE_SIZE + 1
    if kind == "madara":
        items = "".join(
            f'<li class="wp-manga-chapter"><a href="/novel/test/chapter-{i}">Chapter {i}</a></li>'
            for i in range(start, min(start + PAGE_SIZE, TOTAL + 1))
        )
        return f'<ul class="wp-manga-chapter-list">{items}</ul>'
    items = "".join(
        f'<li><a href="/chapter/{i}.html">Chapter {i}: Story {i}</a></li>'
        for i in range(start, min(start + PAGE_SIZE, TOTAL + 1))
    )
    return f"<ul>{items}</ul>"


def nav(base, page, mode="query"):
    links = []
    for p in range(1, TOTAL_PAGES + 1):
        if mode == "path":
            href = f"{base}/page/{p}/" if p > 1 else f"{base}/"
        else:
            href = f"{base}?page={p}"
        cls = "page-numbers current" if p == page else "page-numbers"
        links.append(f'<a class="{cls}" href="{href}">{p}</a>')
    return f'<nav class="pagination">{" ".join(links)}</nav>'


def html_page(title, body):
    return f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>{title}</title>
<meta property="og:title" content="{title}"><meta name="author" content="Pagination Author">
</head><body><main>{body}</main></body></html>"""


def generic_page(page):
    body = f"""<div class="entry-content"><h1>Generic Paginated Book</h1>
<p>Table of contents.</p>{chapter_links("generic", page)}{nav("/generic", page)}</div>"""
    return html_page("Generic Paginated Book", body)


def path_page(page):
    body = f"""<div class="entry-content"><h1>Path Paginated Book</h1>
<p>Table of contents.</p>{chapter_links("generic", page)}{nav("/path", page, "path")}</div>"""
    return html_page("Path Paginated Book", body)


def madara_page(page):
    body = f"""<div class="post-title"><h1>Madara Paginated Book</h1></div>
<div class="summary_image"><img src="/cover.png"></div>
{chapter_links("madara", page)}{nav("/madara", page)}"""
    return html_page("Madara Paginated Book", body)


def nextonly_page(page):
    start = (page - 1) * PAGE_SIZE + 1
    items = "".join(
        f'<li><a href="/chapter/{i}.html">Chapter {i}: Story {i}</a></li>'
        for i in range(start, min(start + PAGE_SIZE, TOTAL + 1))
    )
    next_link = (
        f'<a rel="next" class="next page-numbers" href="/nextonly?step={page + 1}">Next</a>'
        if page < TOTAL_PAGES
        else ""
    )
    body = f"""<div class="entry-content"><h1>Next-only Paginated Book</h1>
<ul>{items}</ul><nav class="pagination">{next_link}</nav></div>"""
    return html_page("Next-only Paginated Book", body)


def select_page(page):
    start = (page - 1) * PAGE_SIZE + 1
    items = "".join(
        f'<li><a href="/chapter/{i}.html">Chapter {i}: Story {i}</a></li>'
        for i in range(start, min(start + PAGE_SIZE, TOTAL + 1))
    )
    options = "".join(
        f'<option value="{p}" data-url="/select?page={p}"{" selected" if p == page else ""}>{p}</option>'
        for p in range(1, TOTAL_PAGES + 1)
    )
    body = f"""<div class="entry-content"><h1>Select Paginated Book</h1>
<ul>{items}</ul></div>
<select id="indexselect" onchange="location=this.value">{options}</select>"""
    return html_page("Select Paginated Book", body)


def lastnum_page(page):
    start = (page - 1) * PAGE_SIZE + 1
    items = "".join(
        f'<li><a href="/chapter/{i}.html">Chapter {i}: Story {i}</a></li>'
        for i in range(start, min(start + PAGE_SIZE, TOTAL + 1))
    )
    links = []
    for p in range(1, TOTAL_PAGES + 1):
        href = f"/lastnum/{p}/" if p > 1 else "/lastnum/"
        links.append(f'<a class="page-numbers" href="{href}">{p}</a>')
    body = f"""<div class="entry-content"><h1>Last Number Paginated Book</h1>
<ul>{items}</ul></div><nav class="pagination">{" ".join(links)}</nav>"""
    return html_page("Last Number Paginated Book", body)


def js_page(page):
    start = (page - 1) * PAGE_SIZE + 1
    items = "".join(
        f'<li><a href="/chapter/{i}.html">Chapter {i}: Story {i}</a></li>'
        for i in range(start, min(start + PAGE_SIZE, TOTAL + 1))
    )
    body = f"""<div class="entry-content"><h1>JS Paginated Book</h1>
<ul>{items}</ul><div id="loadmore" class="load-more" data-page="{page + 1 if page < TOTAL_PAGES else page}"></div></div>"""
    return html_page("JS Paginated Book", body)


def pure_page(page):
    start = (page - 1) * PAGE_SIZE + 1
    items = "".join(
        f'<li><a href="/chapter/{i}.html">Chapter {i}: Story {i}</a></li>'
        for i in range(start, min(start + PAGE_SIZE, TOTAL + 1))
    )
    body = f"""<div class="entry-content"><h1>Pure JS Paginated Book</h1>
<ul>{items}</ul></div>"""
    return html_page("Pure JS Paginated Book", body)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        parsed = urlparse(self.path)
        path = parsed.path.rstrip("/") or "/"
        query = parse_qs(parsed.query)
        try:
            page_no = int(query.get("page", ["1"])[0])
        except ValueError:
            page_no = 1

        if path == "/generic":
            html = generic_page(page_no)
        elif path == "/path" or path.startswith("/path/page/"):
            if path.startswith("/path/page/"):
                try:
                    page_no = int(path.rsplit("/", 1)[-1])
                except ValueError:
                    page_no = 1
            html = path_page(page_no)
        elif path == "/madara":
            html = madara_page(page_no)
        elif path == "/nextonly":
            try:
                page_no = int(query.get("step", ["1"])[0])
            except ValueError:
                page_no = 1
            html = nextonly_page(page_no)
        elif path == "/select":
            html = select_page(page_no)
        elif path == "/js":
            html = js_page(page_no)
        elif path == "/jspure":
            html = pure_page(page_no)
        elif path == "/lastnum" or path.startswith("/lastnum/"):
            if path.startswith("/lastnum/"):
                try:
                    page_no = int(path.strip("/").split("/")[-1])
                except ValueError:
                    page_no = 1
            html = lastnum_page(page_no)
        elif path.startswith("/chapter/") and path.endswith(".html"):
            number = path.split("/")[-1].split(".")[0]
            html = html_page(
                f"Chapter {number}",
                f'<div class="entry-content"><h1>Chapter {number}</h1><p>Body of chapter {number}.</p></div>',
            )
        elif path.startswith("/novel/test/chapter-"):
            number = path.rsplit("-", 1)[-1]
            html = html_page(
                f"Chapter {number}",
                f'<div class="reading-content"><div class="text-left"><h1>Chapter {number}</h1><p>Madara body {number}.</p></div></div>',
            )
        else:
            self.send_response(404)
            self.end_headers()
            return

        data = html.encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


if __name__ == "__main__":
    HTTPServer(("127.0.0.1", 8767), Handler).serve_forever()
