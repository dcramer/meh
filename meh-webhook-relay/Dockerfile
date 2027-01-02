FROM node:24-slim
WORKDIR /app
COPY package.json package-lock.json .npmrc ./
RUN npm ci --omit=dev --ignore-scripts
COPY src ./src
ENV PORT=8789
ENV ADDRESS=0.0.0.0
EXPOSE 8789
CMD ["node", "src/node_server.ts"]
