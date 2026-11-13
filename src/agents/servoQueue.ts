// Keep native lifecycle calls ordered even across React unmount/remount and URL changes.
const tails = new Map<string, Promise<unknown>>();

export function enqueueServo<T>(space: string, work: () => Promise<T>): Promise<T> {
  const result = (tails.get(space) ?? Promise.resolve()).catch(() => {}).then(work);
  tails.set(space, result);
  const clear = () => { if (tails.get(space) === result) tails.delete(space); };
  void result.then(clear, clear);
  return result;
}
