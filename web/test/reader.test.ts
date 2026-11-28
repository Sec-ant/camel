import "./browser.ts";
import assert from "node:assert/strict";
import { test } from "node:test";
import { storedComic } from "../src/reader.ts";

test("a reopened image folder keeps the original comic name", async () => {
  const image = new File(["image"], "01.png");
  const manifest = new File(['{"kind":"images","name":"Volume 2"}'], "reader.json");
  const root = {
    async getFileHandle(name: string) {
      assert.equal(name, "reader.json");
      return { getFile: async () => manifest };
    },
    async getDirectoryHandle(name: string) {
      assert.equal(name, "comic");
      return {
        async *values() {
          yield { kind: "file", getFile: async () => image };
        },
      };
    },
  } as unknown as FileSystemDirectoryHandle;

  assert.deepEqual(await storedComic(root), { kind: "images", name: "Volume 2", files: [image] });
});
