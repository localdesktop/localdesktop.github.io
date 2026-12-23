import React from "react";
import Link from "@docusaurus/Link";

export type Post = { title: string; date: string; permalink: string; description: string };

const day = new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });

export default function Posts({ posts }: { posts: Post[] }) {
  return posts.map(({ title, date, permalink, description }) => (
    <Link key={permalink} to={permalink} className="ld-post">
      <time dateTime={date}>{day.format(new Date(date))}</time>
      <strong>{title}</strong>
      <span>{description}</span>
    </Link>
  ));
}
