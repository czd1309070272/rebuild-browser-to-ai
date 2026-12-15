// Runs only as host code on a resolved element. Never accepts JS from a package.
function selection(expected, additions, cache = new Map()) {
  const reject = error => ({error});
  if (!this.isConnected || this.matches(':disabled')) return reject('stale or disabled control');
  const page = {origin:location.origin,url:location.href,epoch:performance.timeOrigin};
  if (expected === 'context') return page;
  if (expected === 'records') {
    if (!this.getClientRects().length || getComputedStyle(this).visibility !== 'visible' ||
        this.matches('input,textarea,select,[contenteditable]') || this.isContentEditable)
      return reject('expected visible non-editable text');
    const text = this.innerText;
    if (typeof text !== 'string' || text.length > 65536) return reject('invalid or oversized text');
    const records = text.split(/\r?\n/).map(s => s.trim()).filter(Boolean);
    if (records.length > 1000) return reject('too many records');
    return {...page, records};
  }
  const native = this.matches('select[multiple]');
  const root = this.closest('.el-cascader');
  if (!native && !root) return reject('unsupported control');
  // Cache normalization only for this batch. Re-read live text, states and
  // identities even when a framework reuses nodes or replaces the entire list.
  const norm = value => {
    if (!cache.has(value)) cache.set(value, value.trim().split(/\s*\/\s*/).join(' / '));
    return cache.get(value);
  };
  let nodes, options, selected;
  if (native) {
    nodes = Array.from(this.options);
    options = nodes.map(o => ({path:o.label.trim(), disabled:o.matches(':disabled')}));
    selected = options.filter((_, i) => nodes[i].selected).map(o => o.path);
  } else {
    if (root.classList.contains('is-disabled')) return reject('disabled selection');
    const tags = [...root.querySelectorAll('.el-cascader__tags .el-tag')];
    selected = tags.map(tag => norm(tag.textContent));
    const collapse = selected.at(-1)?.match(/^\+\s*(\d+)$/);
    if (collapse) selected.pop();
    if (selected.some(s => !s || /^\+\s*\d/.test(s))) return reject('incomplete tags');
    if (new Set(selected).size !== selected.length) return reject('duplicate selected paths');
    const reading = expected === 'verify' || expected === 'step';
    const search = root.querySelector('input.el-cascader__search-input');
    // Element Plus resets the filter to a space after each pick, retaining the visible list.
    const focused = search && search === document.activeElement;
    if (!reading && !focused)
      return reject('focus the cascader search field and type a filter first');
    const lists = [...document.querySelectorAll('.el-cascader__suggestion-panel')]
      .filter(el => el.getClientRects().length && getComputedStyle(el).visibility !== 'hidden');
    if (reading && lists.length === 0 && !collapse) return {selected, ...page, ready:false};
    if (lists.length !== 1) return reading && !lists.length ? {retry:true} : reject('expected one visible search result list');
    nodes = [...lists[0].querySelectorAll('.el-cascader__suggestion-item')];
    if (!nodes.length) return reading ? {retry:true} : reject('wait for search results');
    options = nodes.map(n => ({path:norm(n.textContent), disabled:n.matches('.is-disabled,[aria-disabled=true]')}));
    const counts = new Map();
    for (const {path} of options) counts.set(path, (counts.get(path) || 0) + 1);
    if (selected.some(s => counts.get(s) > 1)) return reject('ambiguous selected path');
    if (collapse) {
      // Trust a filtered view only if it accounts for every tag, including the hidden count.
      const checked = nodes.filter(n => n.matches('.is-checked,[aria-selected=true],[aria-checked=true]'))
        .map(n => norm(n.textContent));
      if (!Number(collapse[1]) || new Set(checked).size !== checked.length ||
          checked.some(path => !path || counts.get(path) !== 1))
        return reject('ambiguous collapsed paths');
      if (checked.length !== selected.length + Number(collapse[1]) ||
          !selected.every(label => checked.includes(label)))
        return reading ? {retry:true} : reject('incomplete tags: visible list does not cover all selected paths');
      selected = checked;
    }
    if (expected === 'step') return {selected, options, nodes, ...page, ready:!!focused};
    if (reading) return {selected, options, kind:'cascader', ...page, ready:!!focused};
  }
  const snap = {options,selected,kind:native?'multi-select':'cascader',...page};
  if (!expected) return snap;
  if (expected.epoch !== page.epoch || expected.url !== snap.url || expected.kind !== snap.kind ||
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
    return {attempted:additions.length};
  }
  // Keep writes bounded. A delayed render ends the batch; only Rust can resume
  // after a fresh gate check and an exact readback of the attempted prefix.
  return (async () => {
    const wanted = new Set(selected);
    const start = performance.now();
    for (let j = 0; j < additions.length; j++) {
      const i = additions[j];
      if (nodes[i].matches('.is-checked,[aria-selected=true],[aria-checked=true]'))
        return reject('unexpected cascader state');
      wanted.add(options[i].path);
      nodes[i].click();
      if (j + 1 === additions.length) break;
      // Cascading reactive components can flush the option, model and tags
      // in separate microtasks. Let a short chain settle without timer clamping.
      // Slower (timer/network) updates fall back to the host readback loop.
      for (let tick = 0; tick < 6; tick++) await Promise.resolve();
      if (performance.now() - start >= 60) return {attempted:j + 1};
      const next = selection.call(this, 'step', [], cache);
      if (next.error) return next;
      if (!next.ready || next.selected.length !== wanted.size ||
          !next.selected.every(path => wanted.has(path)) || performance.now() - start >= 60)
        return {attempted:j + 1};
      if (next.url !== page.url || next.epoch !== page.epoch ||
          next.options.length !== options.length ||
          next.options.some((o,k) => o.path !== options[k].path || o.disabled !== options[k].disabled))
        return reject('candidates changed during batch');
      nodes = next.nodes;
    }
    return {attempted:additions.length};
  })();
}
