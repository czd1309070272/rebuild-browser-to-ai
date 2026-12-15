// Pure planner. The host owns all browser actions and verifies each proposed index.
function plan({ input, options }) {
  const index = new Map();
  options.forEach(({ path }, i) => {
    index.set(path, index.has(path) ? null : i);
    const sep = path.lastIndexOf(" / ");
    if (sep >= 0) {
      const leaf = path.slice(sep + 3);
      index.set(leaf, index.has(leaf) ? null : i);
    }
  });
  return input.map(key => index.get(key) ?? null);
}
