export type Check<T> = (value: unknown) => value is T;

export const text: Check<string> = (value): value is string => typeof value === "string";
export const boolean: Check<boolean> = (value): value is boolean => typeof value === "boolean";

export function record<T extends object>(fields: { [K in keyof T]: Check<T[K]> }): Check<T> {
  return (value): value is T => {
    if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
    const data = value as Record<string, unknown>;
    return (Object.keys(fields) as (keyof T & string)[]).every(
      (key) => Object.hasOwn(data, key) && fields[key](data[key]),
    );
  };
}

export function array<T>(check: Check<T>, limit: number): Check<T[]> {
  return (value): value is T[] => Array.isArray(value) && value.length <= limit && value.every(check);
}

export function nullable<T>(check: Check<T>): Check<T | null> {
  return (value): value is T | null => value === null || check(value);
}

export function oneOf<const T extends string>(...values: T[]): Check<T> {
  return (value): value is T => values.some((item) => item === value);
}
