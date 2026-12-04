import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

export default defineConfig({
  plugins: [react(), {
    name: 'fontsource-modern-webview',
    enforce: 'pre',
    transform(code, id) {
      // Tauri v2 webviews support WOFF2. Keep every family and unicode subset;
      // omit only the duplicate WOFF fallback from Fontsource stylesheets.
      if (!/node_modules[/\\]@fontsource[/\\].*\.css(?:\?|$)/.test(id)) return
      return code.replace(/(format\(['"]woff2['"]\))\s*,\s*url\([^)]*\.woff\)\s*format\(['"]woff['"]\)/g, '$1')
    },
  }],
  clearScreen: false,
  esbuild: {
    minifyWhitespace: true,
    minifyIdentifiers: false,
    minifySyntax: false,
  },
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
  build: {
    outDir: 'dist',
    // Mermaid/ELK/Cytoscape 等可视化库本身体积较大，保持独立分包并提高提示阈值。
    chunkSizeWarningLimit: 2000,
    rollupOptions: {
      output: {
        // Tauri API 同时被静态和动态引用；统一为公共包，避免落入业务包后重复分包警告。
        onlyExplicitManualChunks: true,
        manualChunks(id) {
          if (/[/\\]node_modules[/\\]@tauri-apps[/\\]/.test(id)) return 'tauri-api'
        },
      },
    },
    // 仅移除空白，保留变量名和表达式结构。此前完整压缩导致 xterm 运行时异常。
    minify: 'esbuild',
  },
})
