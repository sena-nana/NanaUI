// What a component instance is told of its life.

/** Call lifecycle hooks. Vue told whom it may of an error in one; where it
 * throws it again, the others run all the same. */
export const hooks = (list) =>
  list?.forEach((hook) => {
    try {
      hook();
    } catch (error) {
      console.error(error);
    }
  });

/** Tell `inst` that it shows (`onActivated`) or does not any more. */
export function activate(inst, active) {
  if (Boolean(inst.active) === active) return;
  inst.active = active;
  hooks(active ? inst.a : inst.da);
}

/** `inst` goes: it is told while all of it is still there. */
export function leave(inst) {
  hooks(inst.bum);
  inst.scope.stop();
}

/** And is gone, its children before it. */
export function gone(inst) {
  if (inst.isUnmounted) return;
  if (inst.active) activate(inst, false);
  hooks(inst.um);
  inst.isUnmounted = true;
}
