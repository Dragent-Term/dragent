import type { Metadata } from "next";
import { Outfit, Inter } from "next/font/google";
import "./globals.css";
import { I18nProvider } from "@/i18n/client";
import { getLocaleAndCatalog } from "@/i18n/server";

const outfit = Outfit({
  variable: "--font-outfit",
  subsets: ["latin"],
});

const inter = Inter({
  variable: "--font-inter",
  subsets: ["latin"],
});

export const metadata: Metadata = {
  title: "Dragent Portal",
  description: "Authentication and Session Handoff Console",
  icons: {
    // Light/dark favicon pair following the browser's colour scheme;
    // the .ico file convention (`src/app/favicon.ico`, dark) remains as
    // the unmediated fallback. The portal itself is dark-themed, so its
    // in-page logo keeps the dark icon.
    icon: [
      {
        url: "/dragent-icon-light.png",
        media: "(prefers-color-scheme: light)",
        type: "image/png",
        sizes: "1024x1024",
      },
      {
        url: "/dragent-icon.png",
        media: "(prefers-color-scheme: dark)",
        type: "image/png",
        sizes: "1024x1024",
      },
      { url: "/favicon.ico", type: "image/x-icon" },
    ],
  },
};

export default async function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode;
}>) {
  // Per-request locale: cookie → Accept-Language → en. Preload here AND in
  // pages: layouts don't re-run on client navigation (contract §7b).
  const { locale, catalog } = await getLocaleAndCatalog();
  return (
    <html
      lang={locale}
      className={`${outfit.variable} ${inter.variable} h-full antialiased`}
    >
      <body className="min-h-full flex flex-col bg-[#111111] text-[#fcfcfc] selection:bg-[#f2612d]/30">
        <I18nProvider locale={locale} initialMessages={{ locale, catalog }}>
          {children}
        </I18nProvider>
      </body>
    </html>
  );
}
