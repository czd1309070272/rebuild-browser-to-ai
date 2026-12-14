function(filling = false, report = false) {
  // Keep live fill/check in sync with the snapshot's choice_state.
  const el = this;
  if (report && !el.isConnected) return null;
  const native = el.control || el;
  if (report && (native.indeterminate || el.getAttribute('aria-checked') === 'mixed')) return 'mixed';
  if (native.matches('input[type=checkbox],input[type=radio]')) return native.checked;
  const aria = el.getAttribute('aria-checked');
  if (aria !== null) return aria === 'true';
  const widget = el.matches('[role=checkbox],[role=radio],[role=switch],[role=menuitemcheckbox],[role=menuitemradio]');
  if (widget && ['true','false'].includes(el.dataset.checked)) return el.dataset.checked === 'true';
  if (widget || filling) {
    const inputs = el.querySelectorAll('input[type=checkbox],input[type=radio]');
    if (inputs.length === 1) return inputs[0].checked;
  }
  if (!widget) return null;
  if (report && (el.dataset.state === 'indeterminate' || el.classList.contains('is-indeterminate'))) return 'mixed';
  if (['checked','on'].includes(el.dataset.state)) return true;
  if (['unchecked','off','indeterminate'].includes(el.dataset.state)) return false;
  return [...el.classList].some(c => /^(?:is-|.*--)?checked$/.test(c));
}
