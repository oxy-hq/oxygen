import type * as React from "react";
/** A section of the record: an icon, a title, and what it holds. */
export function Section({
  icon,
  title,
  aside,
  children
}: {
  icon: React.ReactNode;
  title: string;
  aside?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <section className='people-section'>
      <header className='people-section__head'>
        <span className='people-section__icon' aria-hidden>
          {icon}
        </span>
        <h3 className='people-section__title'>{title}</h3>
        {aside && <span className='people-section__aside'>{aside}</span>}
      </header>
      {children}
    </section>
  );
}

