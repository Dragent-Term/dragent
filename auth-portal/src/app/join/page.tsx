"use client";

import { Suspense, useEffect, useState } from "react";
import { useSearchParams } from "next/navigation";
import { ShieldAlert, Loader2 } from "lucide-react";
import WasmViewer from "@/components/WasmViewer";

// The shared-session join page. The viewing experience — navbar, presence stack,
// terminal, request-edit, "Open Dragent" — is the Dragent desktop app compiled
// to WebAssembly (`WasmViewer`), which opens its own gateway WebSocket and reads
// the session credentials straight from this page's URL (`?session=&secret=`).
// React only guards for a complete invite link and mounts the wasm.

export default function JoinPage() {
  return (
    <Suspense
      fallback={
        <div className="min-h-screen flex items-center justify-center bg-[#111111]">
          <Loader2 className="w-6 h-6 animate-spin text-gray-500" />
        </div>
      }
    >
      <JoinContent />
    </Suspense>
  );
}

function JoinContent() {
  const searchParams = useSearchParams();
  const session = searchParams.get("session");
  const secret = searchParams.get("secret");
  // A shared agent chat is end-to-end encrypted, and this page's own code
  // could read its key from the fragment. The web page never shows it: it
  // asks for the app instead.
  const [sharedChat, setSharedChat] = useState(false);
  const [hash, setHash] = useState("");
  const [checked, setChecked] = useState(false);

  useEffect(() => {
    const now = window.location.hash;
    setHash(now);
    setSharedChat(now.startsWith("#chat-share="));
    setChecked(true);
  }, []);

  if (!checked) {
    return (
      <div className="min-h-screen flex items-center justify-center bg-[#111111]">
        <Loader2 className="w-6 h-6 animate-spin text-gray-500" />
      </div>
    );
  }

  if (sharedChat) {
    const appHref = `dragent://join?session=${encodeURIComponent(
      session ?? "",
    )}&secret=${encodeURIComponent(secret ?? "")}${hash}`;
    return (
      <div className="min-h-screen flex items-center justify-center bg-[#111111] p-6">
        <div className="flex max-w-md flex-col items-start gap-3 rounded-lg border border-white/10 bg-white/5 p-5 text-sm text-gray-300">
          <ShieldAlert className="w-5 h-5 shrink-0 text-amber-300" />
          <div className="text-base font-medium text-white">
            This shared chat opens in the Dragent app
          </div>
          <div>
            Open this link in Dragent. If it doesn&apos;t open, update Dragent
            to the newest version, then try again.
          </div>
          <a
            href={appHref}
            className="mt-1 inline-flex items-center justify-center rounded-lg bg-white px-4 py-2 text-sm font-medium text-black"
          >
            Open in Dragent
          </a>
        </div>
      </div>
    );
  }

  if (!session || !secret) {
    return (
      <div className="min-h-screen flex items-center justify-center bg-[#111111] p-6">
        <div className="flex items-start gap-3 p-4 rounded-lg bg-rose-500/10 border border-rose-500/20 text-sm text-rose-300 max-w-md">
          <ShieldAlert className="w-5 h-5 mt-0.5 shrink-0" />
          <div>
            This invite link is incomplete or has expired. Ask the host to share a
            fresh link.
          </div>
        </div>
      </div>
    );
  }

  return <WasmViewer />;
}
