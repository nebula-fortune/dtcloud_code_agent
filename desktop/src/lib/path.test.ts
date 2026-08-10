import { describe, expect, it } from "vitest";
import { joinPath, pathBasename, pathDirname } from "./path";

describe("cross-platform path helpers", () => {
  it.each([
    ["/home/user/app/main.ts", "main.ts"],
    ["C:\\Users\\user\\app\\main.ts", "main.ts"],
    ["C:\\Users\\user\\app\\", "app"],
  ])("gets basename from %s", (path, expected) => {
    expect(pathBasename(path)).toBe(expected);
  });

  it.each([
    ["/home/user/app/main.ts", "/home/user/app"],
    ["C:\\Users\\user\\app\\main.ts", "C:\\Users\\user\\app"],
    ["C:\\main.ts", "C:\\"],
  ])("gets dirname from %s", (path, expected) => {
    expect(pathDirname(path)).toBe(expected);
  });

  it("joins using the parent path separator", () => {
    expect(joinPath("C:\\Users\\user", "app")).toBe("C:\\Users\\user\\app");
    expect(joinPath("/home/user", "app")).toBe("/home/user/app");
  });
});
