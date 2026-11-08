// Blocks of change between two versions of a file, line by line, in the same shape as Monaco's
// ILineChange: line numbers are 1-based, and an end of 0 means that side has no lines; the
// block then sits right after its start line (0 = before the first line).

export interface Hunk {
  originalStartLineNumber: number;
  originalEndLineNumber: number;
  modifiedStartLineNumber: number;
  modifiedEndLineNumber: number;
}

/** `lines` with lines start..end (1-based; end 0 = an empty range after `start`) swapped for `from`'s from-range. */
export function splice(lines: string[], start: number, end: number, from: string[], fromStart: number, fromEnd: number) {
  const insert = fromEnd === 0 ? [] : from.slice(fromStart - 1, fromEnd);
  const out = [...lines];
  if (end === 0) out.splice(start, 0, ...insert);
  else out.splice(start - 1, end - start + 1, ...insert);
  return out;
}

export const splitLines = (text: string) => text.split(/\r?\n/);

// Past this many cells the middle of the file is shown as one block rather than diffed line by line.
const MAX_CELLS = 4_000_000;

/** The blocks that turn `a` into `b`. */
export function diffLines(a: string[], b: string[]): Hunk[] {
  // Agents usually touch a few places; the shared start and end need no table.
  let pre = 0;
  while (pre < a.length && pre < b.length && a[pre] === b[pre]) pre++;
  let suf = 0;
  while (suf < a.length - pre && suf < b.length - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;
  const n = a.length - pre - suf;
  const m = b.length - pre - suf;
  if (!n && !m) return [];
  if (n * m > MAX_CELLS || !n || !m) return [block(pre, n, pre, m)];

  // Longest common subsequence of the middle, read back into runs of differing lines.
  const w = m + 1;
  const lcs = new Uint32Array((n + 1) * w);
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--)
      lcs[i * w + j] = a[pre + i] === b[pre + j] ? lcs[(i + 1) * w + j + 1] + 1 : Math.max(lcs[(i + 1) * w + j], lcs[i * w + j + 1]);

  const out: Hunk[] = [];
  let i = 0, j = 0, si = 0, sj = 0;
  const flush = () => {
    if (i > si || j > sj) out.push(block(pre + si, i - si, pre + sj, j - sj));
  };
  while (i < n || j < m) {
    if (i < n && j < m && a[pre + i] === b[pre + j]) {
      flush();
      i++;
      j++;
      si = i;
      sj = j;
    } else if (j < m && (i >= n || lcs[i * w + j + 1] >= lcs[(i + 1) * w + j])) j++;
    else i++;
  }
  flush();
  return out;
}

/** A block of `n` lines of a at 0-based `ai`, against `m` lines of b at `bj`. */
function block(ai: number, n: number, bj: number, m: number): Hunk {
  return {
    originalStartLineNumber: n ? ai + 1 : ai,
    originalEndLineNumber: n ? ai + n : 0,
    modifiedStartLineNumber: m ? bj + 1 : bj,
    modifiedEndLineNumber: m ? bj + m : 0,
  };
}
