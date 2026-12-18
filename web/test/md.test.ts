import { describe, expect, test } from "bun:test";
import { resolveEditBuffer, splitDocBody } from "../src/md";

describe("resolveEditBuffer", () => {
  test("places caret on a blank line below a new H1-only TODO note", () => {
    const content = "---\ntype: task\n---\n\n# Buy milk\n";

    const out = resolveEditBuffer(content, { kind: "new_paragraph" });

    expect(out.value).toBe("# Buy milk\n\n");
    expect(out.caret).toBe(out.value.length);
  });

  test("places caret on a blank line below a URL TODO note without touching the URL", () => {
    const content = "---\ntype: task\n---\n\n# watch more\n\nhttps://example.com/v\n";

    const out = resolveEditBuffer(content, { kind: "new_paragraph" });

    expect(out.value).toBe("# watch more\n\nhttps://example.com/v\n\n");
    expect(out.caret).toBe(out.value.length);
  });

  test("normalizes existing trailing newlines and CRLF without stacking blank lines", () => {
    const out = resolveEditBuffer("# Task\r\n\r\n", { kind: "new_paragraph" });

    expect(out.value).toBe("# Task\n\n");
    expect(out.caret).toBe(8);
  });

  test("does not prepend blank lines for an empty body", () => {
    const out = resolveEditBuffer("---\ntype: task\n---\n\n", { kind: "new_paragraph" });

    expect(out.value).toBe("");
    expect(out.caret).toBe(0);
  });

  test("preserves start, end, and block placements", () => {
    const content = "---\ntags: [a]\n---\n\n# Title\n\nFirst para.\n\nSecond para.\n";
    const { body } = splitDocBody(content);

    expect(resolveEditBuffer(content, { kind: "start" })).toEqual({ value: body, caret: 0 });
    expect(resolveEditBuffer(content, { kind: "end" })).toEqual({ value: body, caret: body.length });

    const blk1 = resolveEditBuffer(content, { kind: "block", index: 1 });
    expect(blk1.value).toBe(body);
    expect(body.slice(0, blk1.caret)).toBe("# Title\n\nFirst para.");
  });
});
