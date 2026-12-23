import { zodResolver } from '@hookform/resolvers/zod';
import { Activity, useEffect, useMemo, useState } from 'react';
import { Controller, useForm } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router';
import z from 'zod';
import { Button } from '@/components/ui/button.tsx';
import {
  Field,
  FieldError,
  FieldGroup,
  FieldLabel,
} from '@/components/ui/field.tsx';
import { Input } from '@/components/ui/input.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import { handOverCurrency } from '@/lib/currency-handover.ts';
import { queryClient } from '@/lib/query-client.ts';
import { createUser, getUsersCount } from '@/services/auth.ts';
import { restoreBackup } from '@/services/backup.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

function Signup() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const setCurrentUser = useCurrentUserStore((state) => state.setCurrentUser);
  const [userCount, setUserCount] = useState<number | null>(null);
  const [restoreOpen, setRestoreOpen] = useState(false);
  const [backupPassword, setBackupPassword] = useState('');
  const [restoreError, setRestoreError] = useState('');
  const [restoring, setRestoring] = useState(false);

  useEffect(() => {
    let active = true;
    void getUsersCount().then((count) => {
      if (active) setUserCount(count);
    }).catch(() => {
      if (active) setUserCount(null);
    });
    return () => { active = false; };
  }, []);

  const formSchema = useMemo(
    () =>
      z
        .object({
          firstname: z.string().min(1, t('First name is required')),
          lastname: z.string().min(1, t('Last name is required')),
          username: z.string().min(1, t('Username is required')),
          password: z
            .string()
            .min(8, t('Password must be at least 8 characters')),
          confirmPassword: z
            .string()
            .min(8, t('Password must be at least 8 characters')),
        })
        .refine((data) => data.password === data.confirmPassword, {
          message: t('Confirm password does not match password'),
          path: ['confirmPassword'],
        }),
    [t],
  );

  const form = useForm<z.infer<typeof formSchema>>({
    resolver: zodResolver(formSchema),
    defaultValues: {
      firstname: '',
      lastname: '',
      username: '',
      password: '',
      confirmPassword: '',
    },
  });

  const onSubmit = async () => {
    const user = form.getValues();
    try {
      const createdUser = await createUser({
        firstname: user.firstname,
        lastname: user.lastname,
        username: user.username,
        password: user.password,
        role: 'admin',
      });
      setCurrentUser({
        id: createdUser.id,
        firstname: createdUser.firstname,
        lastname: createdUser.lastname,
        username: createdUser.username,
        role: createdUser.role,
      });
      navigate('/');
    } catch (error) {
      if (error instanceof BackendError && error.code === 'USERNAME_TAKEN') {
        form.setError('username', {
          type: 'manual',
          message: t('Username is already taken, please use another username'),
        });
      }
    }
  };

  const onRestoreBackup = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setRestoreError('');
    setRestoring(true);
    try {
      const result = await restoreBackup(null, backupPassword);
      if (result.status === 'restored') {
        // A restore can bring in a database from before the upgrade.
        await handOverCurrency();
        useCurrentUserStore.setState({ currentUser: null });
        localStorage.removeItem('user');
        useInventoryStore.getState().clear();
        queryClient.clear();
        navigate('/login');
      }
    } catch (error) {
      setRestoreError(error instanceof BackendError ? error.message : t('backup.error.GENERIC'));
    } finally {
      setRestoring(false);
    }
  };

  return (
    <div className="flex justify-center h-full overflow-y-auto app-safe-area safe-area-top safe-area-bottom">
      <div className="my-auto p-4 w-full max-w-[400px] min-w-0">
        <h1 className="text-3xl font-semibold pb-2">{t('Welcome')}</h1>
        <p className="text-lg pb-10">
          {t('Please fill this form as the first user')}
        </p>
        <form onSubmit={form.handleSubmit(onSubmit)}>
          <FieldGroup>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <Controller
                name="firstname"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('First name')}</FieldLabel>
                    <Input
                      {...field}
                      aria-invalid={fieldState.invalid}
                      autoComplete="off"
                    />
                    <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                      <FieldError errors={[fieldState.error]} />
                    </Activity>
                  </Field>
                )}
              />
              <Controller
                name="lastname"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Last name')}</FieldLabel>
                    <Input
                      {...field}
                      aria-invalid={fieldState.invalid}
                      autoComplete="off"
                    />
                    <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                      <FieldError errors={[fieldState.error]} />
                    </Activity>
                  </Field>
                )}
              />
            </div>
            <Controller
              name="username"
              control={form.control}
              render={({ field, fieldState }) => (
                <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Username')}</FieldLabel>
                  <Input
                    {...field}
                    aria-invalid={fieldState.invalid}
                    autoComplete="off"
                  />
                  <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                    <FieldError errors={[fieldState.error]} />
                  </Activity>
                </Field>
              )}
            />
            <Controller
              name="password"
              control={form.control}
              render={({ field, fieldState }) => (
                <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Password')}</FieldLabel>
                  <Input
                    {...field}
                    type="password"
                    aria-invalid={fieldState.invalid}
                    autoComplete="off"
                  />
                  <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                    <FieldError errors={[fieldState.error]} />
                  </Activity>
                </Field>
              )}
            />
            <Controller
              name="confirmPassword"
              control={form.control}
              render={({ field, fieldState }) => (
                <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Confirm password')}</FieldLabel>
                  <Input
                    {...field}
                    type="password"
                    aria-invalid={fieldState.invalid}
                    autoComplete="off"
                  />
                  <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                    <FieldError errors={[fieldState.error]} />
                  </Activity>
                </Field>
              )}
            />
          </FieldGroup>
          <Button className="mt-12 w-full">{t('Submit')}</Button>
        </form>
        {userCount === 0 && (
          <div className="mt-6 border-t pt-4">
            {!restoreOpen ? (
              <button className="min-h-11 w-full rounded-md border px-4" type="button" onClick={() => setRestoreOpen(true)}>
                {t('backup.restoreFromBackup')}
              </button>
            ) : (
              <form className="flex min-w-0 flex-col gap-3" onSubmit={onRestoreBackup}>
                <label className="flex min-w-0 flex-col gap-1 text-sm">
                  {t('backup.password')}
                  <Input type="password" autoComplete="current-password" required value={backupPassword} onChange={(event) => setBackupPassword(event.target.value)} />
                </label>
                <Button className="w-full" disabled={restoring}>{t('backup.restore')}</Button>
                <Button className="w-full" type="button" variant="outline" onClick={() => setRestoreOpen(false)}>{t('Cancel')}</Button>
                {restoreError && <p className="text-sm text-destructive" role="alert">{restoreError}</p>}
              </form>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

export default Signup;
