import { describe, expect, it } from "vitest";
import { projectNameFromPath } from "./titleBarUtils";

describe("projectNameFromPath", () => {
  it.each([
    ["/home/user/project", "project"],
    ["/home/user/project/", "project"],
    ["C:\\Users\\user\\project", "project"],
    ["C:\\Users\\user\\project\\", "project"],
    ["/", "/"],
  ])("extracts the final path segment from %s", (path, expected) => {
    expect(projectNameFromPath(path)).toBe(expected);
  });
});
