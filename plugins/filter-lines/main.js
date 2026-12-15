function plan({input, records}) {
  return records.flatMap((line, i) =>
    input.some(term => term === '*' || line.includes(term)) ? [i] : []);
}
