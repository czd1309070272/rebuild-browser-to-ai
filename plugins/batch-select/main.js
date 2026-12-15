// Pure planner. The host owns all browser actions and verifies each proposed index.
function plan({ input, options }) {
  const index = new Map();
  options.forEach(({ path }, i) => {
    for (const key of new Set([path, path.split(" / ").pop()])) {
      index.set(key, index.has(key) ? null : i);
    }
  });
  return input.map(key => index.get(key) ?? null);
}
