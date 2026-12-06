// Mock Tauri bridge used for headless UI tests.
(() => {
  const chapters = Array.from({ length: 120 }, (_, i) => ({
    index: i + 1,
    title: `Chapter ${i + 1}: The Story Continues`,
    url: `http://mock.invalid/chapter/${i + 1}`,
  }));

  window.__TAURI__ = {
    app: {
      getVersion: async () => "1.0.29",
    },
    core: {
      invoke: async (command, args) => {
        if (command === "list_adapters") {
          return [{ id: "generic", label: "Generic (mock)" }];
        }
        if (command === "load_chapters") {
          return {
            adapter: "Generic (mock)",
            title: "The Test Book",
            author: "Test Author",
            language: "en",
            publisher: "Test Site",
            description: "Mock description",
            subjects: ["Fantasy", "Adventure"],
            chapters,
          };
        }
        if (command === "build_epub") {
          window.__buildRequest = args.req;
          return {
            path: args.req.output,
            chapters: args.req.chapters.length,
            images: 0,
            seconds: 0.1,
            title: args.req.title,
          };
        }
        if (command === "open_file" || command === "reveal_path") {
          return null;
        }
        return null;
      },
    },
    event: {
      listen: async (_name, handler) => {
        window.__progressHandler = handler;
        return () => {};
      },
    },
    dialog: {
      save: async (options) => {
        window.__saveOptions = options;
        const extension = options?.filters?.[0]?.extensions?.[0] || "txt";
        return `C:/mock/output.${extension}`;
      },
    },
  };
})();
