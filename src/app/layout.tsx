import type { Metadata } from "next";
import { Geist, Geist_Mono, Raleway } from "next/font/google";
import "./globals.css";
import { cn } from "@/lib/utils";
import { AppShell } from "@/components/app-shell";
import { LiveProvider } from "@/components/live";
import { TooltipProvider } from "@/components/ui/tooltip";

const raleway = Raleway({ subsets: ["latin"], variable: "--font-sans" });

const geistSans = Geist({
  variable: "--font-geist-sans",
  subsets: ["latin"],
});

const geistMono = Geist_Mono({
  variable: "--font-geist-mono",
  subsets: ["latin"],
});

export const metadata: Metadata = {
  title: "Folio",
  description: "A context graph that keeps AI agents' memory organised, correct, and provable.",
};

export default function RootLayout({ children }: LayoutProps<"/">) {
  return (
    <html
      lang="en"
      className={cn("h-full", "antialiased", geistSans.variable, geistMono.variable, "font-sans", raleway.variable)}
    >
      <body className="min-h-full">
        <TooltipProvider>
          <LiveProvider>
            <AppShell>{children}</AppShell>
          </LiveProvider>
        </TooltipProvider>
      </body>
    </html>
  );
}
