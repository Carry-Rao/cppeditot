import { describe, expect, it } from "vitest";

import {
  basename,
  dirname,
  formatSource,
  isCppLike,
  isCppSource,
  joinPath,
  languageForPath,
  normalizePathKey,
  warningTitle,
} from "./format";

describe("path helpers", () => {
  it("handles unix paths", () => {
    expect(basename("/home/u/main.cpp")).toBe("main.cpp");
    expect(dirname("/home/u/main.cpp")).toBe("/home/u");
    expect(joinPath("/home/u", "main.cpp")).toBe("/home/u/main.cpp");
    expect(joinPath("/home/u/", "main.cpp")).toBe("/home/u/main.cpp");
  });

  it("handles windows paths", () => {
    expect(basename("C:\\work\\main.cpp")).toBe("main.cpp");
    expect(dirname("C:\\work\\main.cpp")).toBe("C:/work");
    expect(joinPath("C:\\work", "main.cpp")).toBe("C:\\work\\main.cpp");
    expect(normalizePathKey("C:\\work\\main.cpp")).toBe("C:/work/main.cpp");
  });

  it("classifies C++ files", () => {
    expect(isCppSource("main.cpp")).toBe(true);
    expect(isCppSource("main.c")).toBe(false);
    expect(isCppLike("vector.hpp")).toBe(true);
    expect(isCppLike("readme.md")).toBe(false);
    expect(languageForPath("main.cc")).toBe("cpp");
    expect(languageForPath("notes.txt")).toBe("plaintext");
  });
});

describe("warning labels", () => {
  it("maps common codes and has a fallback", () => {
    expect(warningTitle("unused-variable")).toBe("未使用的变量");
    expect(warningTitle("shadow")).toBe("变量遮蔽");
    expect(warningTitle("some-new-warning")).toContain("some-new-warning");
    expect(warningTitle(null)).toBe("编译器警告");
  });

  it("labels compiler sources", () => {
    expect(formatSource("system")).toBe("系统");
    expect(formatSource("local")).toBe("本地安装");
    expect(formatSource("systemManaged")).toBe("系统目录安装");
  });
});
