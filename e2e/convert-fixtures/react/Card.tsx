import type { ReactNode } from "react";

interface Props {
  heading?: ReactNode;
  children?: ReactNode;
}

export default function Card({ heading, children }: Props) {
  return (
    <section className="card">
      {heading}
      <div className="body">{children}</div>
    </section>
  );
}
