import type { ReactNode, RefCallback, RefObject } from "react";
import type { useInputHistory } from "../hooks/useInputHistory";
import { InputHistoryDropdown } from "./InputHistoryDropdown";

interface FindBarProps {
  query: string;
  onQueryChange: (value: string) => void;
  /** Count / status text, e.g. "2 / 5" or "No matches". */
  label: string;
  onPrev: () => void;
  onNext: () => void;
  onClose: () => void;
  history: ReturnType<typeof useInputHistory>;
  /** `useFocusReturn()` ref: hands focus back when the bar unmounts. */
  returnRef: RefCallback<HTMLElement>;
  disabled?: boolean;
  children?: ReactNode;
}

/** Find bar shared by the file viewer and the compare diff window. */
export function FindBar({ query, onQueryChange, label, onPrev, onNext, onClose, history, returnRef, disabled, children }: FindBarProps) {
  return (
    <div className="viewer__find-bar" ref={returnRef}>
      <input
        ref={history.inputRef as RefObject<HTMLInputElement>}
        type="text"
        className="viewer__find-input"
        data-testid="viewer-find-input"
        placeholder="Find…"
        value={query}
        onChange={e => onQueryChange(e.target.value)}
        onKeyDown={e => {
          if (e.defaultPrevented || e.nativeEvent.isComposing || disabled) return;
          history.onKeyDown(e);
          if (e.defaultPrevented) return;
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            history.addToHistory(query);
            onClose();
          } else if (e.key === "Enter" && !e.ctrlKey && !e.metaKey && !e.altKey) {
            e.preventDefault();
            e.stopPropagation();
            history.addToHistory(query);
            if (e.shiftKey) onPrev(); else onNext();
          }
        }}
        spellCheck={false}
      />
      {history.isOpen && (
        <InputHistoryDropdown
          anchorEl={history.inputRef.current}
          items={history.items}
          activeIndex={history.activeIndex}
          onSelect={history.selectItem}
          onClose={history.close}
        />
      )}
      <span className="viewer__find-count">{label}</span>
      <button className="viewer__find-nav" data-testid="viewer-find-previous" onClick={onPrev} title="Previous (Shift+Enter)" aria-label="Previous occurrence" aria-keyshortcuts="Shift+Enter">↑</button>
      <button className="viewer__find-nav" data-testid="viewer-find-next" onClick={onNext} title="Next (Enter)" aria-label="Next occurrence" aria-keyshortcuts="Enter">↓</button>
      <button className="viewer__find-close" data-testid="viewer-find-close" onClick={onClose} title="Close (Esc)" aria-label="Close find">×</button>
      {children}
    </div>
  );
}
