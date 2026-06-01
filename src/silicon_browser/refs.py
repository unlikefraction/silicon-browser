"""The ``@ref`` snapshot system.

``snapshot`` walks the live DOM, assigns every (optionally interactive-only)
element a stable reference like ``@e1``, and records an absolute XPath for each so
later commands (``click @e1``) can resolve it without fragile CSS selectors. The
ref map is persisted in the session state file.
"""

from __future__ import annotations

from playwright.sync_api import Locator, Page

from .state import SessionState

# JS executed in the page to produce a flat, ref-tagged element list. Keeping the
# walk in-page (one round trip) is far faster than per-node CDP calls.
_SNAPSHOT_JS = r"""
(interactiveOnly) => {
  const INTERACTIVE_TAGS = new Set(
    ['A','BUTTON','INPUT','SELECT','TEXTAREA','SUMMARY','OPTION','LABEL']);
  const INTERACTIVE_ROLES = new Set(
    ['button','link','checkbox','radio','textbox','combobox','menuitem',
     'tab','switch','option','searchbox','slider','spinbutton']);

  const isVisible = (el) => {
    const style = window.getComputedStyle(el);
    if (style.visibility === 'hidden' || style.display === 'none') return false;
    if (parseFloat(style.opacity || '1') === 0) return false;
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };

  const isInteractive = (el) => {
    if (INTERACTIVE_TAGS.has(el.tagName)) {
      if (el.tagName === 'INPUT' && el.type === 'hidden') return false;
      if (el.disabled) return false;
      return true;
    }
    const role = el.getAttribute('role');
    if (role && INTERACTIVE_ROLES.has(role)) return true;
    if (el.hasAttribute('onclick')) return true;
    if (el.getAttribute('tabindex') && el.getAttribute('tabindex') !== '-1') return true;
    if (el.isContentEditable) return true;
    return false;
  };

  const roleOf = (el) => {
    const explicit = el.getAttribute('role');
    if (explicit) return explicit;
    const map = {A:'link', BUTTON:'button', SELECT:'combobox',
      TEXTAREA:'textbox', IMG:'image', H1:'heading', H2:'heading',
      H3:'heading', H4:'heading', H5:'heading', H6:'heading',
      NAV:'navigation', MAIN:'main', UL:'list', OL:'list', LI:'listitem'};
    if (el.tagName === 'INPUT') {
      const t = (el.type || 'text').toLowerCase();
      if (['checkbox'].includes(t)) return 'checkbox';
      if (['radio'].includes(t)) return 'radio';
      if (['button','submit','reset'].includes(t)) return 'button';
      return 'textbox';
    }
    return map[el.tagName] || el.tagName.toLowerCase();
  };

  const nameOf = (el) => {
    const pick = (s) => (s || '').replace(/\s+/g, ' ').trim();
    let n = pick(el.getAttribute('aria-label'));
    if (n) return n;
    if (el.getAttribute('aria-labelledby')) {
      const ref = document.getElementById(el.getAttribute('aria-labelledby'));
      if (ref) { n = pick(ref.innerText); if (n) return n; }
    }
    n = pick(el.getAttribute('alt')) || pick(el.getAttribute('placeholder'))
      || pick(el.getAttribute('title'));
    if (n) return n;
    if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') {
      n = pick(el.value); if (n) return n;
    }
    // Prefer own text; fall back to short innerText.
    n = pick(el.textContent);
    if (n.length > 120) n = n.slice(0, 120) + '…';
    return n;
  };

  const xpathOf = (el) => {
    if (el.id) return `//*[@id=${JSON.stringify(el.id)}]`;
    const parts = [];
    let cur = el;
    while (cur && cur.nodeType === 1 && cur.tagName !== 'HTML') {
      let i = 1;
      let sib = cur.previousElementSibling;
      while (sib) { if (sib.tagName === cur.tagName) i++; sib = sib.previousElementSibling; }
      parts.unshift(`${cur.tagName.toLowerCase()}[${i}]`);
      cur = cur.parentElement;
    }
    return '/html/' + parts.join('/');
  };

  const out = [];
  let counter = 0;
  const walk = (el, depth) => {
    if (!(el instanceof Element)) return;
    const visible = isVisible(el);
    const interactive = visible && isInteractive(el);
    if (visible && (interactive || !interactiveOnly)) {
      const name = nameOf(el);
      // Skip pure-structural noise in interactive-only mode.
      const keep = interactive || (!interactiveOnly && (name || el.children.length === 0));
      if (keep) {
        counter += 1;
        out.push({
          ref: 'e' + counter,
          depth,
          tag: el.tagName.toLowerCase(),
          role: roleOf(el),
          name,
          interactive,
          xpath: xpathOf(el),
        });
      }
    }
    for (const child of el.children) walk(child, depth + 1);
  };
  walk(document.body, 0);
  return out;
}
"""


def take_snapshot(page: Page, state: SessionState, interactive_only: bool) -> list[dict]:
    """Run the snapshot, update the state's ref map, and return the node list."""
    nodes: list[dict] = page.evaluate(_SNAPSHOT_JS, interactive_only)
    state.refs = {
        n["ref"]: {"xpath": n["xpath"], "role": n["role"], "name": n["name"]}
        for n in nodes
    }
    return nodes


def normalize_ref(ref: str) -> str:
    """Accept ``@e1``, ``e1`` (or even ``1``) and return the canonical key ``e1``."""
    r = ref.strip().lstrip("@")
    if r.isdigit():
        r = f"e{r}"
    return r


class RefError(Exception):
    """Raised when a ref is unknown (e.g. snapshot is stale or never taken)."""


def resolve(page: Page, state: SessionState, ref: str) -> Locator:
    """Resolve an ``@ref`` to a Playwright locator using the stored XPath."""
    key = normalize_ref(ref)
    entry = state.refs.get(key)
    if entry is None:
        raise RefError(
            f"Unknown ref '@{key}'. Run `silicon-browser snapshot` first "
            "(refs change when the page changes)."
        )
    return page.locator(f"xpath={entry['xpath']}").first
