import { useLayoutEffect, useRef, type ComponentPropsWithoutRef } from "react";

const stack: HTMLElement[] = [];
const tabbable = "button:not(:disabled), a[href], input:not([type=hidden]):not(:disabled), select:not(:disabled), textarea:not(:disabled), summary, [tabindex]";

function focusable(container: HTMLElement) {
  return Array.from(container.querySelectorAll<HTMLElement>(tabbable)).filter((item) => {
    const style = window.getComputedStyle(item);
    return item.tabIndex >= 0 && !item.closest("[hidden], [inert]") &&
      style.display !== "none" && style.visibility !== "hidden";
  });
}

interface Props extends ComponentPropsWithoutRef<"div"> {
  label: string;
  onDismiss?: () => void;
}

export default function DialogSurface({ label, onDismiss, children, ...props }: Props) {
  const root = useRef<HTMLDivElement>(null);
  const dismiss = useRef(onDismiss);
  useLayoutEffect(() => { dismiss.current = onDismiss; }, [onDismiss]);

  useLayoutEffect(() => {
    const element = root.current;
    if (!element) return;
    const previous = document.activeElement;
    stack.push(element);
    const isTop = () => stack[stack.length - 1] === element;
    const focusStart = () => (
      element.querySelector<HTMLElement>("[data-dialog-focus]") ?? focusable(element)[0] ?? element
    ).focus();
    focusStart();

    const onKeyDown = (event: KeyboardEvent) => {
      if (!isTop() || event.defaultPrevented || event.isComposing) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        dismiss.current?.();
      } else if (event.key === "Tab") {
        const items = focusable(element);
        const first = items[0];
        const last = items[items.length - 1];
        const active = document.activeElement;
        if (!first || !items.some((item) => item === active) || active === (event.shiftKey ? first : last)) {
          event.preventDefault();
          (event.shiftKey ? last ?? element : first ?? element).focus();
        }
      }
    };
    const onFocus = (event: FocusEvent) => {
      if (isTop() && event.target instanceof Node && !element.contains(event.target)) focusStart();
    };
    document.addEventListener("keydown", onKeyDown);
    document.addEventListener("focusin", onFocus);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
      document.removeEventListener("focusin", onFocus);
      const index = stack.lastIndexOf(element);
      if (index >= 0) stack.splice(index, 1);
      const remaining = stack[stack.length - 1];
      if (previous instanceof HTMLElement && previous.isConnected && (!remaining || remaining.contains(previous))) {
        previous.focus();
      }
    };
  }, []);

  return <div {...props} ref={root} role="dialog" aria-modal="true" aria-label={label} tabIndex={-1}>{children}</div>;
}
