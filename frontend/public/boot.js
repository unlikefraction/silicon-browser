// Runs synchronously in <head>, before any framework code. Keep it plain ES5: no modules, no build step.
// 1. One-use secrets (the Accounts callback ?state=&code=, the live invitation #grant=) leave the address bar and history
//    before Next.js or the app reads the URL. The app reads the captured entry URL exactly once (src/lib/entry.ts).
//    Plain anchors such as /docs/api#sharing stay.
// 2. The theme is applied before first paint so the page never flashes the wrong colours.
// 3. Someone who is signed in goes from the home page straight to their browsers. /#home always shows the home page.
(function () {
  var root = document.documentElement, href = location.href, path = location.pathname, hash = location.hash;
  if (location.search || hash === '#home' || /[=&]/.test(hash) || (hash && /^\/(auth|sessions)\//.test(path))) history.replaceState(null, '', path);
  Object.defineProperty(window, '__sbEntry', { value: href, configurable: true });

  var theme = null, signedIn = false;
  try {
    theme = localStorage.getItem('silicon-browser:theme');
    for (var index = 0; index < localStorage.length; index++) {
      var key = localStorage.key(index);
      if (key && key.indexOf('silicon-browser:session:v4:') === 0 && JSON.parse(localStorage.getItem(key)).active) signedIn = true;
    }
  } catch (error) { /* Storage can be blocked or damaged: follow the system, and show the public page. */ }
  if (theme !== 'light' && theme !== 'dark') {
    theme = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  root.setAttribute('data-theme', theme);
  if (signedIn) {
    root.setAttribute('data-signed-in', '');
    if (path === '/' && hash !== '#home') { root.style.visibility = 'hidden'; location.replace('/sessions'); }
  }
})();
