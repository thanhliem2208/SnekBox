import { build } from "esbuild";
import postcss from "postcss";
import tailwind from "tailwindcss";
import { copyFile, writeFile } from "node:fs/promises";

await build({
  entryPoints: ["Dashboard.jsx"],
  bundle: true,
  minify: true,
  outfile: "../ui/assets/dashboard.js",
  define: { "process.env.NODE_ENV": '"production"' },
});
const css = await postcss([
  tailwind({
    content: ["./Dashboard.jsx"],
    prefix: "dt-",
    corePlugins: { preflight: false },
  }),
]).process("@tailwind utilities;", { from: undefined });
await writeFile("../ui/assets/dashboard-utilities.css", css.css);
for (const subset of ["latin", "vietnamese"]) {
  await copyFile(
    "node_modules/@fontsource-variable/inter/files/inter-" +
      subset +
      "-wght-normal.woff2",
    "../ui/assets/dashboard-" + subset + ".woff2",
  );
}
await copyFile(
  "node_modules/@fontsource-variable/inter/LICENSE",
  "../ui/assets/dashboard-font-license.txt",
);
