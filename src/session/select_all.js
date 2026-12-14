function(watch) {
  // Selection and classification share one CDP call. Ordinary fields return immediately.
  if (this.select) {
    try { this.select(); } catch (_) {}
  } else {
    const ed = this.isContentEditable ? this : this.querySelector('[contenteditable=""],[contenteditable=true]');
    if (ed) {
      ed.focus();
      const range = document.createRange();
      range.selectNodeContents(ed);
      const sel = getSelection();
      sel.removeAllRanges();
      sel.addRange(range);
    }
  }
  if (!watch || !this.matches('input[type=text],input[type=search],input:not([type]),[role=combobox],[role=searchbox]')) return;
  const field = this;
  const combo = field.closest('[role=combobox],[aria-autocomplete],[aria-haspopup=listbox],[aria-haspopup=tree]');
  const search = field.matches('input[type=search],[role=searchbox],[list]') ||
    /(?:^|[^a-z])(?:search|filter)|搜索|搜寻|查找|筛选|检索/i.test([field.placeholder,field.name,field.id,field.getAttribute('aria-label')].join(' '));
  // Custom pickers often pair a read-only display with a separate filter field.
  // The two fields may be in separate wrappers. Inspect only small local groups.
  const picker = !combo && !search && (() => {
    for (let p = field, depth = 0; p && depth < 4 && p !== document.body; p = p.parentElement, depth++) {
      if (/(?:^|[-_\s])(cascader|autocomplete|typeahead|combobox|multiselect)(?:$|[-_\s])/i.test(p.className)) return true;
      if (!field.placeholder || p === field || p.childElementCount > 8) continue;
      for (const child of p.children) {
        if (child.contains(field)) continue;
        const display = child.matches('input[readonly]') ? child :
          child.childElementCount <= 8 && [...child.children].find(el => el.matches('input[readonly]'));
        if (display && display.placeholder === field.placeholder) return true;
      }
    }
    return false;
  })();
  if (!combo && !search && !picker && !field.hasAttribute('aria-controls')) return;

  // The promise stays in the browser. Only a boolean crosses CDP, never the query or result text.
  return new Promise(resolve => {
    const root = field.getRootNode();
    const lists = '[role=listbox],[role=option],[role=tree],[role=treeitem],[role=grid],[role=row],[aria-live],ul,ol,li,tbody,datalist';
    const results = /(?:^|[-_\s])(results?|suggestions?|options?|dropdown|autocomplete|menu)(?:$|[-_\s])/i;
    const done = changed => {
      observer.disconnect();
      clearTimeout(timer);
      resolve(changed);
    };
    const observer = new MutationObserver(records => {
      const owner = field.getAttribute('aria-controls') || field.getAttribute('aria-owns') ||
        combo?.getAttribute('aria-controls') || field.getAttribute('list');
      const linked = owner && owner.trim().split(/\s+/).slice(0, 8)
        .map(id => root.getElementById?.(id)).filter(Boolean);
      for (const m of records) {
        const el = m.target.nodeType === 1 ? m.target : m.target.parentElement;
        if (!el || el === field || el.closest('[aria-busy=true]')) continue;
        if (m.type === 'attributes' && (el.hidden || el.getAttribute('aria-hidden') === 'true')) continue;
        if (m.type === 'childList' && !m.addedNodes.length) continue; // clearing stale suggestions
        if (linked ? linked.some(target => target.contains(el)) : el.closest(lists)) return done(true);
        if (!linked) {
          for (let p = el, depth = 0; p && depth < 4; p = p.parentElement, depth++) {
            if (results.test(p.id) || results.test(p.getAttribute('class'))) return done(true);
          }
        }
        for (const node of m.addedNodes) {
          if (node.nodeType !== 1) continue;
          if (linked ? linked.some(target => node.contains(target)) : node.matches(lists) || results.test(node.id) || results.test(node.getAttribute('class'))) return done(true);
        }
      }
    });
    const timer = setTimeout(() => done(false), 600);
    observer.observe(root, {subtree:true, childList:true, characterData:true, attributes:true,
      attributeFilter:['aria-busy','aria-hidden','hidden','aria-selected']});
  });
}
