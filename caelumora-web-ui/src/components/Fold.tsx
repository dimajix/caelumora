// What the chat folds under one toggle (issues 263, 690): a heading beside a chevron and an icon,
// what it holds indented below it while open - open as its caller says until the user chooses.

import React, {useState} from 'react';
import {ChevronDown, ChevronRight, type LucideIcon} from 'lucide-react';

interface FoldProps {
  /** What it holds, as an icon beside the chevron. */
  icon: LucideIcon;
  /** What the toggle says. */
  heading: React.ReactNode;
  /** Whether it is open while the user has not chosen. */
  open: boolean;
  /** What it holds, shown while open; nothing where it holds nothing yet. */
  children?: React.ReactNode;
}

export const Fold: React.FC<FoldProps> = ({icon: Icon, heading, open: unchosen, children}) => {
  // What the user chose, if they did: it outweighs what its caller says.
  const [chosen, setChosen] = useState<boolean | null>(null);
  const open = chosen ?? unchosen;
  return (
    // As wide as the chat: the messages in it are as wide as every other.
    <div>
      <button
        type="button"
        onClick={() => setChosen(!open)}
        aria-expanded={open}
        className="flex items-start gap-1 text-left text-xs text-gray-600 dark:text-gray-300 opacity-80 hover:opacity-100 focus:opacity-100"
      >
        <span className="flex items-center gap-1 shrink-0 mt-px">
          {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          <Icon size={13} />
        </span>
        <span>{heading}</span>
      </button>
      {open && children && (
        <div className="mt-2 pl-3 border-l-2 border-gray-200 dark:border-gray-600 space-y-4">
          {children}
        </div>
      )}
    </div>
  );
};
