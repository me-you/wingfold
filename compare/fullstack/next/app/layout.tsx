import "./style.css";
import Link from "next/link";

export default function Layout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body>
        <header>
          <Link href="/">HN</Link>
          <Link href="/about">about</Link>
        </header>
        <main>{children}</main>
      </body>
    </html>
  );
}
