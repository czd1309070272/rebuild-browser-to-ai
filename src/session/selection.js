// Runs only as host code on a resolved element. Never accepts JS from a package.
function (expected, additions) {
  const reject = error => ({error});
  if (!this.isConnected || this.matches(':disabled')) return reject('stale or disabled control');
  const native = this.matches('select[multiple]');
  const root = this.closest('.el-cascader');
  if (!native && !root) return reject('unsupported control');
  const norm = value => value.trim().split(/\s*\/\s*/).join(' / ');
  let nodes, options, selected;
  if (native) {
    nodes = Array.from(this.options);
    options = nodes.map(o => ({path:o.label.trim(), disabled:o.matches(':disabled')}));
    selected = options.filter((_, i) => nodes[i].selected).map(o => o.path);
  } else {
    if (root.querySelector('.el-cascader__collapse-tags,.el-cascader__collapse-tags-tooltip') ||
        root.classList.contains('is-disabled')) return reject('collapsed or disabled selection');
    const tags = [...root.querySelectorAll('.el-cascader__tags .el-tag')];
    selected = tags.map(tag => norm(tag.textContent));
    if (selected.some(s => !s || /^\+\s*\d/.test(s))) return reject('incomplete tags');
    const search = root.querySelector('input.el-cascader__search-input');
    if (!search || search !== document.activeElement || !search.value.trim())
      return reject('focus the cascader search field and type a filter first');
    const lists = [...document.querySelectorAll('.el-cascader__suggestion-panel')]
      .filter(el => el.getClientRects().length && getComputedStyle(el).visibility !== 'hidden');
    if (lists.length !== 1) return reject('expected one visible search result list');
    nodes = [...lists[0].querySelectorAll('.el-cascader__suggestion-item')];
    if (!nodes.length) return reject('wait for search results');
    options = nodes.map(n => ({path:norm(n.textContent), disabled:n.matches('.is-disabled,[aria-disabled=true]')}));
  }
  const snap = {options,selected,kind:native?'multi-select':'cascader',url:location.href};
  if (!expected) return snap;
  if (expected.url !== snap.url || expected.kind !== snap.kind ||
      JSON.stringify(expected.selected) !== JSON.stringify(selected) ||
      expected.options.length !== options.length ||
      options.some((o,i) => o.path !== expected.options[i].path || o.disabled !== expected.options[i].disabled))
    return reject('selection or candidates changed');
  if (additions.some(i => !options[i] || options[i].disabled || selected.includes(options[i].path)))
    return reject('invalid addition');
  if (native) {
    for (const i of additions) nodes[i].selected = true;
    this.dispatchEvent(new Event('input', {bubbles:true}));
    this.dispatchEvent(new Event('change', {bubbles:true}));
  } else {
    if (additions.length !== 1 || nodes[additions[0]].classList.contains('is-checked'))
      return reject('unexpected cascader state');
    nodes[additions[0]].click();
  }
  return {ok:true};
}
