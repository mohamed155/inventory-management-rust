import type { ConflictChoice } from '@/lib/backend.ts';
import { AssignForm } from './assign-form.tsx';
import { CoverForm } from './cover-form.tsx';
import { EditForm } from './edit-form.tsx';
import { ConfirmForm, NumberForm } from './number-form.tsx';
import { PaymentsForm } from './payments-form.tsx';
import { PromoteForm } from './promote-form.tsx';
import { SideForm } from './side-form.tsx';
import { TargetForm } from './target-form.tsx';
import { type ChoiceFormProps, useReport } from './types.ts';
import { ValueForm } from './value-form.tsx';

/** Choices that need nothing from the user. */
function Plain({ kind, onChange }: ChoiceFormProps & { kind: 'keep' | 'delete' | 'returned' }) {
  useReport({ kind }, onChange);
  return null;
}

/** The form of one choice. `formId` and `onSubmit` are used by `edit`, which submits itself. */
export function ChoiceForm(
  props: ChoiceFormProps & { formId: string; onSubmit: (choice: ConflictChoice) => void },
) {
  const { kind } = props.option;
  switch (kind) {
    case 'keep':
    case 'delete':
    case 'returned':
      return <Plain {...props} kind={kind} />;
    case 'value':
      return <ValueForm {...props} />;
    case 'keep_side':
    case 'adopt':
      return <SideForm {...props} kind={kind} />;
    case 'edit':
      return <EditForm {...props} />;
    case 'count':
    case 'amount':
      return <NumberForm {...props} kind={kind} />;
    case 'assign':
      return <AssignForm {...props} />;
    case 'promote':
      return <PromoteForm {...props} />;
    case 'swap':
    case 'move':
      return <TargetForm {...props} kind={kind} />;
    case 'remove':
      return <PaymentsForm {...props} />;
    case 'cover':
      return <CoverForm {...props} />;
    case 'confirm':
      return <ConfirmForm {...props} />;
    default:
      return null;
  }
}
