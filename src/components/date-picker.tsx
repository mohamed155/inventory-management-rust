import { ChevronDownIcon, X } from 'lucide-react';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button.tsx';
import { Calendar } from '@/components/ui/calendar.tsx';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover.tsx';
import { isMobilePlatform } from '@/lib/backend.ts';

function DatePicker({
  value,
  onChange,
  placeholder,
  className,
  dismissable,
  minDate,
  maxDate,
  ...props
}: {
  value?: Date | undefined;
  onChange?: (date: Date | undefined) => void;
  className?: string;
  placeholder?: string;
  dismissable?: boolean;
  minDate?: Date | undefined;
  maxDate?: Date | undefined;
}) {
  const { t } = useTranslation();

  const [open, setOpen] = useState<boolean>(false);
  const [date, setDate] = useState<Date | undefined>(value);

  useEffect(() => {
    setDate(value);
  }, [value]);

  return (
    // A modal popover adds its own scroll lock. Inside a Radix dialog, the dialog's lock would
    // otherwise block finger scrolling in this portaled popover. Mobile only, so desktop is unchanged.
    <Popover
      open={open}
      onOpenChange={(open) => setOpen(open)}
      modal={isMobilePlatform()}
    >
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="outline"
          id="date"
          className={`w-full flex justify-between ${className ?? ''}`}
          {...props}
        >
          {date
            ? date.toLocaleDateString('en-GB')
            : placeholder
              ? placeholder
              : t('Select Date')}
          {date && dismissable ? (
            <div
              className="text-destructive p-0! pointer-coarse:flex pointer-coarse:min-h-11 pointer-coarse:min-w-11 pointer-coarse:items-center pointer-coarse:justify-center"
              {...{
                onClick: (e) => {
                  e.preventDefault();
                  setDate(undefined);
                  onChange?.(undefined);
                },
              }}
            >
              <X />
            </div>
          ) : (
            <ChevronDownIcon />
          )}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        className="w-auto overflow-hidden p-0 pointer-coarse:max-h-(--radix-popover-content-available-height) pointer-coarse:overflow-y-auto pointer-coarse:overscroll-contain"
        align="start"
      >
        <Calendar
          mode="single"
          selected={date}
          captionLayout="dropdown"
          startMonth={minDate}
          endMonth={maxDate}
          hidden={[
            ...(minDate ? [{ before: minDate }] : []),
            ...(maxDate ? [{ after: maxDate }] : []),
          ]}
          onSelect={(date) => {
            setDate(date);
            onChange?.(date);
            setOpen(false);
          }}
        />
      </PopoverContent>
    </Popover>
  );
}

export default DatePicker;
