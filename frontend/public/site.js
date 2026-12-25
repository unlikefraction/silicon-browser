// The public pages work without this. It adds one thing: buttons that copy the code next to them.
(function () {
  if (!navigator.clipboard) return;
  document.documentElement.setAttribute('data-copy-ready', '');
  document.addEventListener('click', function (event) {
    var button = event.target instanceof Element && event.target.closest('[data-copy]');
    if (!button) return;
    navigator.clipboard.writeText(button.getAttribute('data-copy')).then(function () {
      var label = button.querySelector('span');
      if (!label) return;
      label.textContent = 'Copied';
      setTimeout(function () { label.textContent = 'Copy'; }, 1600);
    }, function () {});
  });
})();
