// A further brief for a sub-agent (issue 690): a task it is given to work on, written whole - not a
// line of a conversation -, given where its sub-agent was started. What it may be, the server says.

import React, {useState} from 'react';
import {X} from 'lucide-react';
import {reportUnlessRefused} from '../errors';
import {Refusal} from './Refusal';

interface BriefDialogProps {
  /** The sub-agent's name. */
  name: string;
  /** Gives the sub-agent `brief`; fails with why. */
  onSubmit: (brief: string) => Promise<void>;
  onClose: () => void;
}

export const BriefDialog: React.FC<BriefDialogProps> = ({name, onSubmit, onClose}) => {
  const [brief, setBrief] = useState('');
  const [refusal, setRefusal] = useState<string | null>(null);
  const [isGiving, setIsGiving] = useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!brief.trim() || isGiving) return;
    setIsGiving(true);
    setRefusal(null);
    try {
      await onSubmit(brief.trim());
      onClose();
    } catch (error) {
      // What fails here is what the channel refuses to record the call for, or a line the server
      // cannot read: an ask that fails is told by its call's failed result, and a brief given
      // while its sub-agent works waits behind the brief before it.
      reportUnlessRefused('Failed to give the brief', error, setRefusal);
    } finally {
      setIsGiving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4"
      onClick={onClose}
      onKeyDown={(e) => { if (e.key === 'Escape') onClose(); }}
    >
      <form
        onSubmit={submit}
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-labelledby="brief-title"
        className="w-full max-w-2xl max-h-full flex flex-col rounded-lg border border-gray-700 bg-gray-900 text-gray-100 shadow-xl"
      >
        <div className="flex items-center gap-2 border-b border-gray-800 p-4">
          <h2 id="brief-title" className="flex-1 font-semibold text-sm truncate">A further brief for {name}</h2>
          <button type="button" onClick={onClose} className="p-1 hover:bg-gray-800 rounded-md" title="Close">
            <X size={16} />
          </button>
        </div>

        <div className="space-y-4 p-4 text-sm overflow-y-auto">
          <div className="text-xs text-gray-400">
            A task with everything needed to work on it: {name} works on it apart and gives back its
            answer here, as it did before.
          </div>
          <textarea
            autoFocus
            value={brief}
            onChange={(e) => setBrief(e.target.value)}
            rows={10}
            className="w-full bg-gray-800 border border-gray-700 rounded-md px-2 py-1 text-sm"
          />
          <Refusal message={refusal} />
        </div>

        <div className="flex justify-end gap-2 border-t border-gray-800 p-4">
          <button type="button" onClick={onClose} className="rounded-md px-3 py-1 text-sm hover:bg-gray-800">
            Cancel
          </button>
          <button
            type="submit"
            disabled={!brief.trim() || isGiving}
            className="rounded-md bg-blue-600 px-3 py-1 text-sm text-white hover:bg-blue-700 disabled:opacity-50"
          >
            {isGiving ? 'Giving…' : 'Give the brief'}
          </button>
        </div>
      </form>
    </div>
  );
};
