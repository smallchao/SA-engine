import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// base 用相对路径：放到 GitHub Pages 的子目录里也能打开
export default defineConfig({ base: './', plugins: [react()] });
