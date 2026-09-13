import { afterEach, describe, expect, it, vi } from "vitest";
import { renderHook, act } from "@testing-library/react";
import {
  loadPersisted,
  savePersisted,
  usePersistedState,
  type PersistedStateOptions,
} from "./storage";

const KEY = "test.shell.value";
const LEGACY = "test.legacy.value";

const numberOptions = (): PersistedStateOptions<number> => ({
  key: KEY,
  parse: (raw) => (typeof raw === "number" ? raw : null),
  defaultValue: () => 42,
});

afterEach(() => {
  localStorage.clear();
  vi.restoreAllMocks();
});

describe("loadPersisted", () => {
  it("returns the parsed value when the key holds valid JSON", () => {
    localStorage.setItem(KEY, "7");
    expect(loadPersisted(numberOptions())).toBe(7);
  });

  it("falls back to the default on corrupted JSON", () => {
    localStorage.setItem(KEY, "{oops");
    expect(loadPersisted(numberOptions())).toBe(42);
  });

  it("falls back to the default when parse rejects the shape", () => {
    localStorage.setItem(KEY, '"not-a-number"');
    expect(loadPersisted(numberOptions())).toBe(42);
  });

  it("falls back to the default when localStorage throws", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    expect(loadPersisted(numberOptions())).toBe(42);
  });
});

describe("legacy key migration", () => {
  it("migrates the first non-null legacy key: read → write new key → delete old key", () => {
    localStorage.setItem(LEGACY, "280");
    const options: PersistedStateOptions<number> = { ...numberOptions(), legacyKeys: [LEGACY] };
    expect(loadPersisted(options)).toBe(280);
    expect(localStorage.getItem(KEY)).toBe("280");
    expect(localStorage.getItem(LEGACY)).toBeNull();
  });

  it("prefers the new key over legacy keys", () => {
    localStorage.setItem(KEY, "1");
    localStorage.setItem(LEGACY, "280");
    const options: PersistedStateOptions<number> = { ...numberOptions(), legacyKeys: [LEGACY] };
    expect(loadPersisted(options)).toBe(1);
    expect(localStorage.getItem(LEGACY)).toBe("280");
  });

  it("keeps the legacy key when writing the new key fails", () => {
    localStorage.setItem(LEGACY, "280");
    const setSpy = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota");
    });
    const options: PersistedStateOptions<number> = { ...numberOptions(), legacyKeys: [LEGACY] };
    expect(loadPersisted(options)).toBe(280);
    expect(localStorage.getItem(LEGACY)).toBe("280");
    setSpy.mockRestore();
  });

  it("uses the custom serializer when migrating", () => {
    localStorage.setItem(LEGACY, "9");
    const options: PersistedStateOptions<number> = {
      ...numberOptions(),
      legacyKeys: [LEGACY],
      serialize: (v) => `n=${v}`,
    };
    expect(loadPersisted(options)).toBe(9);
    expect(localStorage.getItem(KEY)).toBe("n=9");
  });
});

describe("savePersisted", () => {
  it("writes JSON by default and honors a custom serializer", () => {
    savePersisted(numberOptions(), 5);
    expect(localStorage.getItem(KEY)).toBe("5");
    savePersisted({ ...numberOptions(), serialize: (v) => `v:${v}` }, 6);
    expect(localStorage.getItem(KEY)).toBe("v:6");
  });

  it("swallows write failures", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota");
    });
    expect(() => savePersisted(numberOptions(), 5)).not.toThrow();
  });
});

describe("usePersistedState", () => {
  it("lazy-initializes from storage and persists every set", () => {
    localStorage.setItem(KEY, "11");
    const { result } = renderHook(() => usePersistedState(numberOptions()));
    expect(result.current[0]).toBe(11);

    act(() => result.current[1](12));
    expect(result.current[0]).toBe(12);
    expect(localStorage.getItem(KEY)).toBe("12");

    act(() => result.current[1]((prev) => prev + 1));
    expect(result.current[0]).toBe(13);
    expect(localStorage.getItem(KEY)).toBe("13");
  });

  it("keeps working (in-memory) when persistence throws", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota");
    });
    const { result } = renderHook(() => usePersistedState(numberOptions()));
    act(() => result.current[1](99));
    expect(result.current[0]).toBe(99);
  });
});
