import { describe, expect, it } from "vitest";
import { resolveWriteType, showsWriteTypeChoice } from "./writeForm";

describe("write type selection from flags", () => {
  it("uses request for characteristics with write only", () => {
    const target = { kind: "characteristic" as const, flags: ["read", "write"] };
    expect(showsWriteTypeChoice(target)).toBe(false);
    expect(resolveWriteType(target, "command")).toBe("request");
  });

  it("uses command when only write-without-response is supported", () => {
    const target = { kind: "characteristic" as const, flags: ["write-without-response"] };
    expect(showsWriteTypeChoice(target)).toBe(false);
    expect(resolveWriteType(target, "request")).toBe("command");
  });

  it("shows a choice when both write modes are supported", () => {
    const target = {
      kind: "characteristic" as const,
      flags: ["write", "write-without-response"],
    };
    expect(showsWriteTypeChoice(target)).toBe(true);
    expect(resolveWriteType(target, "request")).toBe("request");
    expect(resolveWriteType(target, "command")).toBe("command");
  });

  it("always uses request for descriptors and ignores flags", () => {
    const target = {
      kind: "descriptor" as const,
      flags: ["write", "write-without-response"],
    };
    expect(showsWriteTypeChoice(target)).toBe(false);
    expect(resolveWriteType(target, "command")).toBe("request");
  });
});
