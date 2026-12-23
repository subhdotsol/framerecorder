import type { Metadata, Viewport } from "next";
import { Caveat, Inter_Tight } from "next/font/google";
import { ClickSound } from "@/components/click-sound";
import "./globals.css";

const interTight = Inter_Tight({
  variable: "--font-inter-tight",
  subsets: ["latin"],
});

/** Handwriting, for the note in the footer */
const caveat = Caveat({
  variable: "--font-caveat",
  subsets: ["latin"],
  weight: "500",
  preload: false,
});

export const metadata: Metadata = {
  title: "Frame Recorder: screen recordings that zoom in where you click",
  description:
    "A free, open source screen recorder and video editor for the Mac. It zooms in where you click, and your videos stay on your Mac.",
};

export const viewport: Viewport = {
  colorScheme: "light",
  themeColor: "#ffffff",
};

export default function RootLayout({ children }: LayoutProps<"/">) {
  return (
    <html lang="en" className={`${interTight.variable} ${caveat.variable} h-full antialiased`}>
      <body className="flex min-h-full flex-col">
        {children}
        <ClickSound />
      </body>
    </html>
  );
}
