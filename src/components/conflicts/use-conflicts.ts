import { useQuery } from '@tanstack/react-query';
import { conflictKeys, getConflictMarks, getConflictSummary } from '@/services/conflicts.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const useUserId = () => useCurrentUserStore((state) => state.currentUser?.id ?? '');

/** What the navigation shows of the signed-in user's conflicts. */
export function useConflictSummary() {
  const userId = useUserId();
  return useQuery({
    queryKey: conflictKeys.summary(userId),
    queryFn: () => getConflictSummary(userId),
    enabled: userId !== '',
  }).data;
}

/** All marks at once: one query, shared by every row that asks. */
export function useConflictMarks() {
  const userId = useUserId();
  return useQuery({
    queryKey: conflictKeys.marks(userId),
    queryFn: () => getConflictMarks(userId),
    enabled: userId !== '',
  }).data;
}
