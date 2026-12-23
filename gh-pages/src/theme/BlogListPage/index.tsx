import React from "react";
import { HtmlClassNameProvider, PageMetadata, ThemeClassNames } from "@docusaurus/theme-common";
import Heading from "@theme/Heading";
import BlogLayout from "@theme/BlogLayout";
import BlogPostItems from "@theme/BlogPostItems";
import SearchMetadata from "@theme/SearchMetadata";
import BlogListPageStructuredData from "@theme/BlogListPage/StructuredData";
import type { Props } from "@theme/BlogListPage";

export default function BlogListPage(props: Props) {
  const { blogTitle, blogDescription } = props.metadata;
  return (
    <HtmlClassNameProvider className={`${ThemeClassNames.wrapper.blogPages} ${ThemeClassNames.page.blogListPage}`}>
      <PageMetadata title={blogTitle} description={blogDescription} />
      <SearchMetadata tag="blog_posts_list" />
      <BlogListPageStructuredData {...props} />
      <BlogLayout sidebar={props.sidebar}>
        <Heading as="h1">{blogTitle}</Heading>
        <BlogPostItems items={props.items} />
      </BlogLayout>
    </HtmlClassNameProvider>
  );
}
